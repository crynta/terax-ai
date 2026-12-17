use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::modules::git::testutil::TestRepo;

use super::*;

const HOST: &str = "github.com";
const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TITLE: &str = "--draft \"quoted\" 'one'\nDeuxième ligne 日本語 $(echo ignored)";
const BODY: &str = "First line\r\n\n\"quoted\" body\nRésumé 日本語\n";

struct Fixture {
    repo: TestRepo,
    gh: PathBuf,
    cancelled: AtomicBool,
    service: PullRequestService,
}

fn repository(host: &str, owner: &str) -> PullRequestRepository {
    PullRequestRepository {
        host: host.into(),
        owner: owner.into(),
        name: "terax".into(),
    }
}

impl Fixture {
    fn new() -> Self {
        let repo = TestRepo::new();
        let gh = repo
            .root
            .join(".git")
            .join(format!("gh{}", std::env::consts::EXE_SUFFIX));
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/modules/pull_requests/tests/gh.rs"
        );
        let compiled = Command::new("rustc")
            .args(["--edition=2021", "-C", "strip=debuginfo", source, "-o"])
            .arg(&gh)
            .status()
            .unwrap();
        assert!(compiled.success());
        let this = Self {
            repo,
            gh,
            cancelled: AtomicBool::new(false),
            service: PullRequestService::default(),
        };
        this.login(HOST, "alice");
        this
    }

    fn login(&self, host: &str, login: &str) {
        self.respond(
            "auth",
            json!({"hosts": {host: [{"active":true,"state":"success","login":login}]}}),
        );
    }

    fn respond(&self, name: &str, value: Value) {
        self.repo
            .write(&format!(".git/{name}.out"), &value.to_string());
    }

    fn calls(&self) -> String {
        self.repo.read(".git/calls")
    }

    fn args(&self, command: &str) -> Vec<String> {
        self.repo
            .read(&format!(".git/{command}.args"))
            .split('\0')
            .map(String::from)
            .collect()
    }

    fn remote(&self, name: &str, url: &str) {
        self.repo.git(&["remote", "add", name, url]);
    }

    fn track(&self, remote: &str, branch: &str) -> String {
        let sha = self.repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        self.repo.git(&[
            "update-ref",
            &format!("refs/remotes/{remote}/{branch}"),
            &sha,
        ]);
        self.repo
            .git(&["branch", "--set-upstream-to", &format!("{remote}/{branch}")]);
        sha
    }

    fn cli(&self) -> Cli<'_> {
        let context = PullRequestContext {
            request_id: "r1".into(),
            repo_root: self.repo.path(),
            workspace: None,
            repository: None,
        };
        let mut cli = Cli::open(&self.repo.registry, &context, &self.cancelled).unwrap();
        cli.gh = self.gh.as_os_str();
        cli
    }
}

fn status(cli: &Cli<'_>, choice: Option<&PullRequestRepository>) -> Result<PullRequestStatus> {
    RepositorySet::status(RepositorySet::resolve(cli, choice))
}

fn create_request() -> CreatePullRequest {
    CreatePullRequest {
        title: TITLE.into(),
        body: BODY.into(),
        base: "trunk".into(),
        draft: true,
    }
}

fn row(number: u32, branch: &str, state: &str) -> Value {
    json!({
        "number":number, "title":TITLE, "url":format!("https://github.com/org/terax/pull/{number}"),
        "headRefName":branch, "headRefOid":SHA,
        "headRepositoryOwner":{"login":"org"}, "headRepository":{"name":"terax"},
        "baseRefName":"trunk", "state":state, "isDraft":false, "mergeStateStatus":"CLEAN",
        "reviewDecision":"", "statusCheckRollup":null
    })
}

fn mixed() -> Value {
    json!([
        {"__typename":"CheckRun","name":"tests","status":"COMPLETED","conclusion":"SUCCESS",
         "startedAt":"2026-01-01T12:59:58.500Z","completedAt":"2026-01-01T14:00:02+01:00","detailsUrl":"https://ci.example.org/1"},
        {"__typename":"StatusContext","context":"legacy","state":"ERROR","targetUrl":"https://ci.example.org/2"},
        {"__typename":"CheckRun","name":"lint","status":"IN_PROGRESS","conclusion":"","completedAt":"0001-01-01T00:00:00Z"},
        {"__typename":"CheckRun","name":"smoke","status":"QUEUED","conclusion":null},
        {"__typename":"CheckRun","name":"last","status":"COMPLETED","conclusion":"SKIPPED","detailsUrl":"file:///local"},
        {"__typename":"CheckRun","name":"docs","status":"COMPLETED","conclusion":"NEUTRAL"},
        {"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"CANCELLED"}
    ])
}

#[test]
fn status_distinguishes_unavailable_cli_auth_and_remotes() {
    use PullRequestStatus::*;
    let f = Fixture::new();
    let mut cli = f.cli();
    assert_eq!(status(&cli, None).unwrap(), NoGithubRemote);
    assert!(!f.repo.exists(".git/calls"));
    f.remote("private", "https://user:password@github.com/org/terax.git");
    assert_eq!(status(&cli, None).unwrap(), NoGithubRemote);
    assert!(!f.repo.exists(".git/calls"));
    f.remote("origin", "git@github.com:org/terax.git");
    let absent = f.repo.root.join("missing");
    cli.gh = absent.as_os_str();
    assert_eq!(status(&cli, None).unwrap(), Missing);
    cli.gh = f.gh.as_os_str();
    f.repo.write(".git/auth.code", "1");
    assert_eq!(status(&cli, None).unwrap(), TooOld);
    f.repo.write(".git/auth.code", "0");
    f.respond("auth", json!({"hosts":{}}));
    assert_eq!(status(&cli, None).unwrap(), SignedOut);
    f.respond(
        "auth",
        json!({"hosts":{HOST:[
            {"active":false,"state":"success","login":"alice"},
            {"active":true,"state":"error","login":"bob"}
        ]}}),
    );
    assert_eq!(status(&cli, None).unwrap(), SignedOut);
    f.track("origin", "main");
    assert_eq!(
        pulls::create(&cli, &f.service, None, create_request())
            .unwrap_err()
            .kind,
        Error::SignedOut
    );
    assert!(f.calls().lines().all(|s| s == "auth"));
    f.login(HOST, "alice");
    assert_eq!(
        status(&cli, None).unwrap(),
        Ready {
            repository: repository(HOST, "org")
        }
    );
    f.repo.git(&[
        "remote",
        "set-url",
        "origin",
        "https://gitlab.com/org/terax.git",
    ]);
    assert_eq!(status(&cli, None).unwrap(), NoGithubRemote);
}

#[test]
fn enterprise_choices_are_distinct_and_cannot_be_forged() {
    use PullRequestStatus::*;
    let f = Fixture::new();
    let host = "code.example.net";
    f.login(host, "alice");
    f.remote("mine", "ssh://git@code.example.net:2222/Alice/Terax.git");
    f.remote("mirror", "https://code.example.net/alice/terax");
    let cli = f.cli();
    let mine = repository(host, "alice");
    let org = repository(host, "org");
    assert_eq!(
        status(&cli, None).unwrap(),
        Ready {
            repository: mine.clone()
        }
    );
    f.remote("company", "git@code.example.net:org/terax.git");
    let choose = ChooseRepository {
        choices: vec![mine, org.clone()],
    };
    assert_eq!(status(&cli, None).unwrap(), choose);
    assert_eq!(
        status(&cli, Some(&repository(host, "elsewhere"))).unwrap(),
        choose
    );
    assert_eq!(status(&cli, Some(&org)).unwrap(), Ready { repository: org });
}

#[test]
fn one_list_handles_drafts_history_forks_and_reused_branch_names() {
    let f = Fixture::new();
    f.remote("upstream", "https://github.com/org/terax.git");
    f.remote("fork", "git@github.com:alice/terax.git");
    f.track("fork", "topic");
    for name in ["merged", "closed", "absent"] {
        f.repo.git(&["branch", name]);
    }
    let mut draft = row(9, "topic", "OPEN");
    draft["headRepositoryOwner"]["login"] = json!("Alice");
    draft["isDraft"] = json!(true);
    draft["mergeStateStatus"] = json!("DRAFT");
    draft["reviewDecision"] = json!("CHANGES_REQUESTED");
    draft["statusCheckRollup"] = mixed();
    let mut newer = draft.clone();
    newer["state"] = json!("CLOSED");
    newer["number"] = json!(11);
    f.respond(
        "list",
        json!([
            row(12, "topic", "OPEN"),
            newer,
            draft,
            row(7, "merged", "MERGED"),
            row(4, "closed", "CLOSED")
        ]),
    );
    let cli = f.cli();
    let base = repository(HOST, "org");
    let names = ["main", "merged", "closed", "absent", "main"]
        .map(String::from)
        .to_vec();
    let list = || pulls::for_branches(&cli, &f.service, Some(&base), names.clone()).unwrap();
    let rows = list();
    let pr = rows[0].pull_request.as_ref().unwrap();
    assert_eq!(pr.number, 9);
    assert_eq!(pr.title, TITLE);
    assert!(pr.draft);
    assert_eq!(pr.merge_state, MergeState::Draft);
    assert_eq!(pr.review_decision, Some(ReviewDecision::ChangesRequested));
    assert_eq!(
        pr.checks,
        CheckCounts {
            passed: 1,
            failed: 2,
            running: 2,
            skipped: 2
        }
    );
    assert_eq!(
        rows[1].pull_request.as_ref().unwrap().state,
        PullRequestState::Merged
    );
    assert_eq!(
        rows[2].pull_request.as_ref().unwrap().state,
        PullRequestState::Closed
    );
    assert!(rows[3].pull_request.is_none());
    assert_eq!(rows[4].pull_request, rows[0].pull_request);
    assert_eq!(list()[0].pull_request, rows[0].pull_request);
    assert_eq!(f.calls(), "auth\nlist\nauth\n");
    let args = f.args("list");
    assert!(args
        .windows(2)
        .any(|p| p == ["--repo", "github.com/org/terax"]));
    assert!(args
        .iter()
        .any(|a| a.contains("head:\"topic\" OR head:\"merged\"")));
    f.repo.write("a", "changed");
    f.repo.commit_all("new head");
    f.respond("list", json!([]));
    assert!(list()[0].pull_request.is_none());
    assert_eq!(f.calls(), "auth\nlist\nauth\nauth\nlist\n");
}

#[test]
fn checks_preserve_status_links_and_nullable_durations() {
    let f = Fixture::new();
    let cli = f.cli();
    let base = repository(HOST, "org");
    let fetch = || checks::fetch(&cli, &base, 7, Some(SHA));
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":[]}));
    assert!(fetch().unwrap().1.is_empty());
    f.respond(
        "view",
        json!({"headRefOid":SHA,"statusCheckRollup":mixed()}),
    );
    let checks = fetch().unwrap().1;
    assert_eq!(checks[0].state, CheckState::Passed);
    assert_eq!(checks[0].duration_ms, Some(3500));
    assert_eq!(checks[1].name, "legacy");
    assert_eq!(checks[1].link.as_deref(), Some("https://ci.example.org/2"));
    assert_eq!(checks[2].state, CheckState::Running);
    assert_eq!(checks[2].duration_ms, None);
    assert_eq!(checks[4].link, None);
    assert_eq!(checks[6].state, CheckState::Failed);
    let many = vec![json!({"name":"test","status":"QUEUED"}); 100];
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":many}));
    f.respond(
        "checks",
        json!([{"name":"pending","state":"PENDING","link":""}]),
    );
    f.repo.write(".git/checks.code", "8");
    assert_eq!(fetch().unwrap().1[0].state, CheckState::Running);
    f.respond(
        "view",
        json!({"headRefOid":"b".repeat(40),"statusCheckRollup":[]}),
    );
    assert_eq!(fetch().unwrap_err().kind, Error::HeadChanged);
}

#[test]
fn counts_every_page_and_rejects_checks_from_a_different_commit() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let mut pr = row(17, "main", "OPEN");
    pr["statusCheckRollup"] = json!(vec![json!({"name":"test","status":"QUEUED"}); 100]);
    f.respond("list", json!([pr]));
    let mut checks = vec![json!({"name":"test","state":"SUCCESS"}); 100];
    checks.push(json!({"name":"last","state":"FAILURE"}));
    f.respond("checks", json!(checks));
    f.repo.write(".git/checks.code", "1");
    let cli = f.cli();
    let list = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]);
    f.respond("view", json!({"headRefOid":"b".repeat(40)}));
    assert_eq!(list().unwrap_err().kind, Error::HeadChanged);
    f.respond("view", json!({"headRefOid":SHA}));
    let result = list().unwrap();
    let counts = &result[0].pull_request.as_ref().unwrap().checks;
    assert_eq!(counts.passed, 100);
    assert_eq!(counts.failed, 1);
    assert_eq!(counts.running, 0);
}

#[test]
fn create_uses_the_pushed_fork_ref_and_only_confirms_the_matching_pr() {
    let f = Fixture::new();
    let host = "code.example.net";
    f.login(host, "alice");
    f.remote("mine", "git@code.example.net:alice/terax.git");
    f.remote("base", "https://code.example.net/org/terax.git");
    let base = repository(host, "org");
    let sha = f.track("mine", "feature/pr");
    let cli = f.cli();
    let create = || pulls::create(&cli, &f.service, Some(&base), create_request());
    let mut created = row(14, "feature/pr", "OPEN");
    let url = "https://code.example.net/org/terax/pull/14";
    created["url"] = json!(url);
    created["headRepositoryOwner"]["login"] = json!("alice");
    created["headRefOid"] = json!(sha);
    f.respond("list", json!([row(42, "feature/pr", "OPEN"), created]));
    f.repo.write(
        ".git/create.out",
        "https://wrong.example.org/org/terax/pull/999",
    );
    assert_eq!(
        create().unwrap(),
        CreatePullRequestResult::Created {
            number: 14,
            url: url.into()
        }
    );
    assert_eq!(f.calls(), "auth\ncreate\nlist\n");
    let args = f.args("create");
    for pair in [
        ["--title", TITLE],
        ["--body-file", "-"],
        ["--base", "trunk"],
        ["--head", "alice:feature/pr"],
        ["--repo", "code.example.net/org/terax"],
    ] {
        assert!(args.windows(2).any(|p| p == pair), "{pair:?}");
    }
    assert!(args.iter().any(|a| a == "--draft"));
    assert!(!args.iter().any(|a| a == BODY || a == "--body"));
    assert_eq!(f.repo.read(".git/body"), BODY);
    assert_eq!(f.repo.git(&["rev-parse", "@{upstream}"]).trim(), sha);
    f.respond("list", json!([]));
    assert_eq!(create().unwrap_err().kind, Error::CreateUnconfirmed);
    assert_eq!(f.calls(), "auth\ncreate\nlist\nauth\ncreate\nlist\n");
}

#[test]
fn create_never_pushes_a_missing_or_ahead_branch() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let cli = f.cli();
    let create = || pulls::create(&cli, &f.service, None, create_request());
    assert_eq!(create().unwrap(), CreatePullRequestResult::NoUpstream);
    let initial = f.track("origin", "main");
    f.repo.write("test", "unpublished");
    f.repo.commit_all("local commit");
    assert_eq!(create().unwrap(), CreatePullRequestResult::UnpushedCommits);
    assert_eq!(f.repo.git(&["rev-parse", "@{upstream}"]).trim(), initial);
    f.repo.git(&["checkout", "--detach", "-q"]);
    assert_eq!(create().unwrap_err().kind, Error::DetachedHead);
    assert!(!f.repo.exists(".git/calls"));
}

#[test]
fn an_interrupted_create_is_never_retried() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.track("origin", "main");
    f.repo.write(".git/create.out", "hang");
    let mut cli = f.cli();
    let request = f.service.start("main", "create").unwrap();
    cli.cancelled = &request.cancelled;
    let mut input = create_request();
    input.body = "x".repeat(192 * 1024);
    std::thread::scope(|s| {
        let task = s.spawn(|| pulls::create(&cli, &f.service, None, input));
        let start = Instant::now();
        while !f.repo.exists(".git/create.args") && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        f.service.cancel_window("main");
        let err = task.join().unwrap().unwrap_err();
        assert_eq!(err.kind, Error::Cancelled);
        assert!(err.message.contains("Check GitHub"));
    });
    assert_eq!(f.calls(), "auth\ncreate\n");
}

#[test]
fn malformed_and_oversized_output_do_not_escape_to_ipc() {
    let f = Fixture::new();
    f.remote("origin", "https://github.com/org/terax.git");
    let cli = f.cli();
    f.repo.write(".git/auth.out", "unexpected characters");
    let e = status(&cli, None).unwrap_err();
    assert_eq!(e.kind, Error::InvalidJson);
    assert!(!serde_json::to_string(&e)
        .unwrap()
        .contains("unexpected characters"));
    f.repo.write(".git/auth.out", "huge");
    assert_eq!(status(&cli, None).unwrap_err().kind, Error::TooLarge);
    f.repo.write(".git/auth.code", "5");
    f.repo.write(".git/auth.out", "not json");
    let e = status(&cli, None).unwrap_err();
    assert_eq!(e.kind, Error::GhFailed);
    assert!(!serde_json::to_string(&e).unwrap().contains("diagnostics"));
}

#[test]
fn cancellation_is_window_scoped_and_stops_a_running_child() {
    let f = Fixture::new();
    let r = f.service.start("main", "request").unwrap();
    assert!(matches!(f.service.start("main", "request"), Err(e) if e.kind == Error::Busy));
    let other = f.service.start("second", "request").unwrap();
    f.repo.write(".git/view.out", "hang");
    let mut cli = f.cli();
    cli.cancelled = &r.cancelled;
    let start = Instant::now();
    std::thread::scope(|s| {
        let handle = s.spawn(|| cli.json::<Value>(&["pr", "view", "1"], "number"));
        while !f.repo.exists(".git/view.args") && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        f.service.cancel("main", Some("request"));
        assert_eq!(handle.join().unwrap().unwrap_err().kind, Error::Cancelled);
    });
    assert!(f.repo.exists(".git/view.args"));
    assert!(!other.cancelled.load(Ordering::Acquire));
    f.service.cancel_window("second");
    assert!(other.cancelled.load(Ordering::Acquire));
    drop(r);
    assert!(f.service.start("main", "request").is_ok());
    let mut cli = f.cli();
    cli.deadline = Instant::now() + Duration::from_millis(200);
    let start = Instant::now();
    assert_eq!(
        cli.json::<Value>(&["pr", "view", "1"], "number")
            .unwrap_err()
            .kind,
        Error::TimedOut
    );
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_grant_for_a_subdirectory_does_not_authorize_the_parent_repo() {
    let repo = TestRepo::new();
    let subdir = repo.root.join("inner");
    std::fs::create_dir(&subdir).unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(&subdir).unwrap();
    let context = PullRequestContext {
        repo_root: subdir.to_string_lossy().into_owned(),
        workspace: None,
        request_id: "r1".into(),
        repository: None,
    };
    assert!(
        matches!(Cli::open(&registry, &context, &AtomicBool::new(false)), Err(e) if e.kind == Error::OutsideWorkspace)
    );
}

#[test]
fn cached_checks_are_bound_to_repo_account_number_and_commit() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.remote("fork", "git@github.com:alice/terax.git");
    let cli = f.cli();
    let fetch = |owner, number, sha: &str| {
        let repo = repository(HOST, owner);
        checks::for_pull_request(&cli, &f.service, Some(&repo), number, Some(sha.into()))
    };
    f.respond(
        "view",
        json!({"headRefOid":SHA,"statusCheckRollup":mixed()}),
    );
    assert_eq!(fetch("org", 7, SHA).unwrap().len(), 7);
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":[]}));
    assert_eq!(fetch("org", 7, SHA).unwrap().len(), 7);
    assert!(fetch("alice", 7, SHA).unwrap().is_empty());
    assert!(fetch("org", 9, SHA).unwrap().is_empty());
    f.login(HOST, "bob");
    assert!(fetch("org", 7, SHA).unwrap().is_empty());
    let new_head = "b".repeat(40);
    f.respond(
        "view",
        json!({"headRefOid":new_head,"statusCheckRollup":mixed()}),
    );
    assert_eq!(fetch("org", 7, &new_head).unwrap().len(), 7);
    f.respond("auth", json!({"hosts":{}}));
    assert_eq!(
        fetch("org", 7, &new_head).unwrap_err().kind,
        Error::SignedOut
    );
    assert_eq!(f.calls().lines().filter(|s| *s == "view").count(), 5);
}

#[test]
fn creation_invalidates_an_empty_result_and_never_uses_an_implicit_head() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    let cli = f.cli();
    let list = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
    f.respond("list", json!([]));
    assert!(list()[0].pull_request.is_none());
    let mut created = row(42, "main", "OPEN");
    created["headRefOid"] = json!(sha);
    f.respond("list", json!([created]));
    f.repo
        .write(".git/create.out", "this output is deliberately not JSON");
    let request = CreatePullRequest {
        draft: false,
        ..create_request()
    };
    pulls::create(&cli, &f.service, None, request).unwrap();
    let args = f.args("create");
    assert!(args.windows(2).any(|p| p == ["--head", "main"]));
    assert!(!args.iter().any(|a| a == "--draft"));
    assert_eq!(list()[0].pull_request.as_ref().unwrap().number, 42);
}

#[test]
fn refuses_bad_input_and_unrelated_hosts_before_creating() {
    let f = Fixture::new();
    let cli = f.cli();
    let request = CreatePullRequest {
        base: "--help".into(),
        ..create_request()
    };
    assert_eq!(
        pulls::create(&cli, &f.service, None, request)
            .unwrap_err()
            .kind,
        Error::InvalidInput
    );
    assert_eq!(
        pulls::for_branches(&cli, &f.service, None, vec!["a:b".into()])
            .unwrap_err()
            .kind,
        Error::InvalidInput
    );
    f.remote("origin", "git@github.com:org/terax.git");
    f.remote("another", "git@github.example.net:alice/terax.git");
    f.track("another", "main");
    let base = repository(HOST, "org");
    assert_eq!(
        pulls::create(&cli, &f.service, Some(&base), create_request())
            .unwrap_err()
            .kind,
        Error::WrongHost
    );
    assert_eq!(f.calls(), "auth\n");
}

#[cfg(windows)]
#[test]
fn wsl_executes_gh_with_a_separate_environment_and_literal_arguments() {
    use crate::modules::workspace::WorkspaceEnv;
    let env = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    let mut cmd = crate::modules::git::workspace_command(
        &env,
        Some("/home/a/repo name"),
        "gh".as_ref(),
        &[("GH_PROMPT_DISABLED", "1")],
    )
    .unwrap();
    cmd.args(["pr", "create", "--title", TITLE]);
    assert_eq!(cmd.get_program(), "wsl.exe");
    let args: Vec<_> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(
        args,
        [
            "-d",
            "Ubuntu",
            "--cd",
            "/home/a/repo name",
            "--exec",
            "/usr/bin/env",
            "GH_PROMPT_DISABLED=1",
            "gh",
            "pr",
            "create",
            "--title",
            TITLE
        ]
    );
}
