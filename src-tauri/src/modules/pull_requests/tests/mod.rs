use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::modules::git::testutil::TestRepo;

use super::*;

const HOST: &str = "github.com";
const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TITLE: &str =
    "--draft \"quoted\" 'one'\nDeuxième ligne \u{65e5}\u{672c}\u{8a9e} $(echo ignored)";
const BODY: &str = "First line\r\n\n\"quoted\" body\nRésumé \u{65e5}\u{672c}\u{8a9e}\n";

struct Fixture {
    repo: TestRepo,
    gh: PathBuf,
    cancelled: watch::Receiver<bool>,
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
            cancelled: watch::channel(false).1,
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
        Cli::open(
            &self.repo.registry,
            &context,
            &self.cancelled,
            Gh::new(&self.gh, None),
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap()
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
    cli.gh = Gh::new(absent, None);
    assert_eq!(status(&cli, None).unwrap(), Missing);
    cli.gh = Gh::new(&f.gh, None);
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

fn page(sha: &str, nodes: Value, more: bool) -> Value {
    json!({"data":{"repository":{"pullRequest":{"headRefOid":sha},"object":{"oid":sha,"statusCheckRollup":{
        "contexts":{"nodes":nodes, "pageInfo":{"hasNextPage":more,"endCursor":more.then_some("next")}}
    }}}}})
}

#[test]
fn checks_preserve_status_links_and_nullable_durations() {
    let f = Fixture::new();
    let cli = f.cli();
    let base = repository(HOST, "org");
    let fetch = || checks::fetch(&cli, &base, 7, Some(SHA));
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":[]}));
    assert!(fetch().unwrap().checks.is_empty());
    f.respond(
        "view",
        json!({"headRefOid":SHA,"statusCheckRollup":mixed()}),
    );
    let checks = fetch().unwrap().checks;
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
        json!([page(
            SHA,
            json!([{"name":"pending","state":"PENDING","link":""}]),
            false
        )]),
    );
    assert_eq!(fetch().unwrap().checks[0].state, CheckState::Running);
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
    let checks: Vec<_> = (0..100)
        .map(|i| json!({"name":format!("test {i}"),"state":"SUCCESS"}))
        .collect();
    let first = page(SHA, json!(checks), true);
    let last = json!([{"name":"last","state":"FAILURE"}]);
    let cli = f.cli();
    let list = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]);
    f.respond(
        "checks",
        json!([first, page(&"b".repeat(40), last.clone(), false)]),
    );
    assert_eq!(list().unwrap_err().kind, Error::HeadChanged);
    f.respond("checks", json!([first]));
    assert_eq!(list().unwrap_err().kind, Error::InvalidJson);
    f.respond("checks", json!([first, page(SHA, last, false)]));
    let result = list().unwrap();
    let counts = &result[0].pull_request.as_ref().unwrap().checks;
    assert_eq!(counts.passed, 100);
    assert_eq!(counts.failed, 1);
    assert_eq!(counts.running, 0);
    assert!(f.args("checks").contains(&format!("oid={SHA}")));
    assert!(f.args("checks").contains(&"number=17".to_string()));
}

#[test]
fn retry_across_pages_keeps_pending_and_unrelated_status_contexts() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let cli = f.cli();
    let mut first: Vec<_> = (0..99)
        .map(|i| json!({"context":format!("ci {i}"),"state":"SUCCESS"}))
        .collect();
    let old = json!({
        "name":"unit","status":"COMPLETED","conclusion":"SUCCESS",
        "checkSuite":{"app":{"id":"a"}, "workflowRun":{
            "id":"run","workflow":{"id":"ci"},"event":"push","runNumber":5,"runAttempt":1
        }}
    });
    let mut new = old.clone();
    new["status"] = json!("QUEUED");
    new["checkSuite"]["workflowRun"]["runAttempt"] = json!(2);
    first.push(old);
    let mut pr = row(9, "main", "OPEN");
    pr["statusCheckRollup"] = json!(first);
    f.respond("list", json!([pr]));
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":first}));
    f.respond(
        "checks",
        json!([
            page(SHA, json!(first), true),
            page(
                SHA,
                json!([new,{"context":"unit","state":"FAILURE"}]),
                false
            )
        ]),
    );
    let branches = pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
    let counts = &branches[0].pull_request.as_ref().unwrap().checks;
    assert_eq!((counts.passed, counts.failed, counts.running), (99, 1, 1));
    let details = checks::for_pull_request(&cli, &f.service, None, 9, Some(SHA.into())).unwrap();
    assert_eq!(details.len(), 101);
    assert_eq!(details[99].state, CheckState::Running);
    assert_eq!(details[100].state, CheckState::Failed);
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
    f.repo.write(".git/create.out", "huge");
    f.respond("list", json!([]));
    assert_eq!(create().unwrap_err().kind, Error::CreateUnconfirmed);
    assert_eq!(f.calls(), "auth\ncreate\nlist\nauth\ncreate\nlist\n");
}

#[test]
fn an_unconfirmed_create_after_a_local_push_can_be_reconciled_without_repeating_either() {
    use crate::modules::git::{
        operations,
        testutil::{git_in, scratch},
    };

    let f = Fixture::new();
    let repo = &f.repo;
    let (_keep, remote) = scratch();
    git_in(&remote, &["init", "-q", "--bare", "-b", "main"]);
    repo.git(&["config", "protocol.allow", "never"]);
    repo.git(&["config", "protocol.file.allow", "always"]);
    f.login("code.example.invalid", "alice");
    let host = "https://code.example.invalid/org/terax.git";
    f.remote("origin", host);
    let push = |publish| {
        repo.git(&["remote", "set-url", "origin", &remote.to_string_lossy()]);
        let result = operations::push(&repo.registry, &repo.path(), publish, &repo.ws);
        repo.git(&["remote", "set-url", "origin", host]);
        assert!(result.unwrap().pushed);
    };
    repo.write(
        ".git/hooks/pre-push",
        "#!/bin/sh\necho push >> .git/pushes\n",
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            repo.root.join(".git/hooks/pre-push"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
    let create = || pulls::create(&f.cli(), &f.service, None, create_request());
    push(true);
    let base = git_in(&remote, &["rev-parse", "refs/heads/main"]);
    repo.write("README.md", "ready\n");
    operations::stage(
        &repo.registry,
        &repo.path(),
        &["README.md".into()],
        &repo.ws,
    )
    .unwrap();
    let commit =
        operations::commit(&repo.registry, &repo.path(), "ready", false, &repo.ws).unwrap();

    assert_eq!(create().unwrap(), CreatePullRequestResult::UnpushedCommits);
    assert!(!repo.exists(".git/calls"));
    assert_eq!(repo.read(".git/pushes"), "push\n");
    assert_eq!(git_in(&remote, &["rev-parse", "refs/heads/main"]), base);

    push(false);
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]).trim(),
        commit.commit_sha
    );
    f.repo.write(".git/create.out", "accepted");
    f.respond("list", json!([]));
    assert_eq!(create().unwrap_err().kind, Error::CreateUnconfirmed);
    assert_eq!(f.calls(), "auth\ncreate\nlist\n");

    let mut created = row(42, "main", "OPEN");
    created["headRefOid"] = json!(commit.commit_sha);
    created["url"] = json!("https://code.example.invalid/org/terax/pull/42");
    f.respond("list", json!([created]));
    let branches = pulls::for_branches(&f.cli(), &f.service, None, vec!["main".into()]).unwrap();
    let found = branches[0].pull_request.as_ref().unwrap();
    assert_eq!(found.number, 42);
    assert_eq!(found.head_commit, commit.commit_sha);
    assert_eq!(f.calls(), "auth\ncreate\nlist\nauth\nlist\n");
    assert_eq!(repo.read(".git/pushes"), "push\npush\n");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), commit.commit_sha);
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]).trim(),
        commit.commit_sha
    );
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
fn create_never_substitutes_a_branch_with_a_shorter_name() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.track("origin", "main");
    f.repo.git(&["checkout", "-qb", "main\u{a0}"]);

    let error = pulls::create(&f.cli(), &f.service, None, create_request()).unwrap_err();
    assert_eq!(error.kind, Error::InvalidInput);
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
    assert!(!*other.cancelled.borrow());
    f.service.cancel_window("second");
    assert!(*other.cancelled.borrow());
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
        matches!(Cli::open(&registry, &context, &watch::channel(false).1, Gh::new("gh", None), Instant::now() + Duration::from_secs(30)), Err(e) if e.kind == Error::OutsideWorkspace)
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

#[test]
fn superseded_runs_do_not_hide_distinct_workflows_or_events() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let run = |workflow, event, attempt, conclusion| {
        json!({
            "name":"test","workflowName":"ci","status":"COMPLETED","conclusion":conclusion,
            "checkSuite":{"app":{"id":"app"},"workflowRun":{
                "event":event,"workflow":{"id":workflow},"runNumber":5,"runAttempt":attempt
            }}
        })
    };
    let rows = json!([
        run("one", "push", 2, "SUCCESS"),
        run("one", "push", 1, "CANCELLED"),
        run("one", "pull_request", 3, "SKIPPED"),
        run("two", "push", 4, "FAILURE")
    ]);
    let projection = json!([{"name":"test","workflowName":"ci","status":"COMPLETED","conclusion":"CANCELLED"},
        {"name":"test","workflowName":"ci","status":"COMPLETED","conclusion":"SUCCESS"}]);
    let mut pr = row(9, "main", "OPEN");
    pr["statusCheckRollup"] = projection.clone();
    f.respond("list", json!([pr]));
    f.respond(
        "view",
        json!({"headRefOid":SHA,"statusCheckRollup":projection}),
    );
    f.respond("checks", json!([page(SHA, rows, false)]));
    let cli = f.cli();
    let result = pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
    assert_eq!(
        result[0].pull_request.as_ref().unwrap().checks,
        CheckCounts {
            passed: 1,
            failed: 1,
            running: 0,
            skipped: 1
        }
    );
    let checks = checks::for_pull_request(&cli, &f.service, None, 9, Some(SHA.into())).unwrap();
    assert_eq!(
        checks.iter().map(|c| c.state).collect::<Vec<_>>(),
        [CheckState::Passed, CheckState::Skipped, CheckState::Failed]
    );
}

#[test]
fn suite_creation_cannot_order_an_unstarted_retry() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let cli = f.cli();
    let suite = json!({"app":{"id":"app"}, "createdAt":"2026-01-01T10:00:00Z"});
    let old = json!({
        "name":"unit", "status":"COMPLETED", "conclusion":"SUCCESS",
        "startedAt":"2026-01-01T10:05:00Z", "checkSuite":suite
    });
    let pending = json!({
        "name":"unit", "status":"QUEUED", "startedAt":null, "checkSuite":suite
    });
    for rows in [json!([old, pending]), json!([pending, old])] {
        let service = PullRequestService::default();
        let mut pr = row(9, "main", "OPEN");
        pr["statusCheckRollup"] = rows.clone();
        f.respond("list", json!([pr]));
        f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":rows}));
        f.respond("checks", json!([page(SHA, rows, false)]));
        let branches = pulls::for_branches(&cli, &service, None, vec!["main".into()]).unwrap();
        let counts = &branches[0].pull_request.as_ref().unwrap().checks;
        let details = checks::for_pull_request(&cli, &service, None, 9, Some(SHA.into())).unwrap();
        assert_eq!((counts.passed, counts.running, details.len()), (1, 1, 2));
        assert!(details.iter().any(|c| c.state == CheckState::Running));
    }
}

#[test]
fn incomplete_run_identity_never_masks_a_failed_or_pending_check() {
    let f = Fixture::new();
    let cli = f.cli();
    let base = repository(HOST, "org");
    let passed = json!({
        "name":"unit", "status":"COMPLETED", "conclusion":"SUCCESS",
        "checkSuite":{"app":{"id":"a"}, "workflowRun":{
            "id":"run","workflow":{"id":"ci"},"event":"push","runNumber":5,"runAttempt":2
        }}
    });
    let mut previous = passed.clone();
    previous["conclusion"] = json!("FAILURE");
    previous["checkSuite"]["workflowRun"]["runAttempt"] = json!(1);
    let mut ambiguous = previous.clone();
    ambiguous["checkSuite"]["workflowRun"]["runAttempt"] = Value::Null;
    let mut other_run = previous.clone();
    other_run["checkSuite"]["workflowRun"]["id"] = json!("different");
    let mut other_number = previous.clone();
    other_number["checkSuite"]["workflowRun"]["runNumber"] = json!(4);
    let mut other_app = previous.clone();
    other_app["checkSuite"]["app"]["id"] = json!("b");
    let mut missing_workflow = previous.clone();
    missing_workflow["checkSuite"]["workflowRun"]["workflow"] = Value::Null;
    let mut queued = previous.clone();
    queued["status"] = json!("QUEUED");
    queued["conclusion"] = Value::Null;
    queued["checkSuite"]["workflowRun"] = Value::Null;
    let mut rows = vec![
        passed,
        previous,
        ambiguous,
        other_run,
        other_number,
        other_app,
        missing_workflow,
        queued,
        json!({"context":"unit","state":"PENDING","createdAt":"2026-01-01T10:00:00Z"}),
        json!({"context":"unit","state":"SUCCESS","createdAt":"2026-01-01T10:15:00Z"}),
    ];
    for _ in 0..2 {
        f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":rows}));
        f.respond("checks", json!([page(SHA, json!(rows), false)]));
        let checks = checks::fetch(&cli, &base, 9, Some(SHA)).unwrap().checks;
        let count = |state| checks.iter().filter(|check| check.state == state).count();
        assert_eq!(count(CheckState::Passed), 2);
        assert_eq!(count(CheckState::Failed), 5);
        assert_eq!(count(CheckState::Running), 2);
        rows.reverse();
    }
}

#[test]
fn a_partial_retry_cannot_clear_two_different_failed_jobs() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let cli = f.cli();
    let job = |id, attempt, conclusion| {
        json!({
            "name":"unit", "status":"COMPLETED","conclusion":conclusion,
            "detailsUrl":format!("https://example.org/jobs/{id}"),
            "checkSuite":{"app":{"id":"a"}, "workflowRun":{
                "id":"run","workflow":{"id":"ci"},"event":"push","runNumber":5,"runAttempt":attempt
            }}
        })
    };
    let mut rows = vec![
        job(1, 1, "FAILURE"),
        job(2, 1, "FAILURE"),
        job(3, 2, "SUCCESS"),
    ];
    for _ in 0..2 {
        let service = PullRequestService::default();
        let mut pr = row(9, "main", "OPEN");
        pr["statusCheckRollup"] = json!(rows);
        f.respond("list", json!([pr]));
        f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":rows}));
        f.respond("checks", json!([page(SHA, json!(rows), false)]));
        let branches = pulls::for_branches(&cli, &service, None, vec!["main".into()]).unwrap();
        let counts = &branches[0].pull_request.as_ref().unwrap().checks;
        assert_eq!((counts.failed, counts.passed), (2, 1));
        let details = checks::for_pull_request(&cli, &service, None, 9, Some(SHA.into())).unwrap();
        assert_eq!(details.len(), 3);
        for (detail, input) in details.iter().zip(&rows) {
            assert_eq!(detail.link.as_deref(), input["detailsUrl"].as_str());
        }
        rows.reverse();
    }
    let rows = json!([
        job(1, 1, "SUCCESS"),
        job(2, 1, "SUCCESS"),
        job(3, 2, "FAILURE"),
        job(4, 3, "SUCCESS")
    ]);
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":rows}));
    f.respond("checks", json!([page(SHA, rows, false)]));
    let details = checks::for_pull_request(&cli, &f.service, None, 9, None).unwrap();
    assert_eq!(details.len(), 4);
    assert_eq!(details[2].state, CheckState::Failed);
}

#[test]
fn local_aliases_share_the_latest_remote_summary_across_different_tips() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    f.repo.git(&["branch", "--track", "alias", "origin/main"]);
    f.repo.git(&["commit", "--allow-empty", "-qm", "local"]);
    let cli = f.cli();
    let mut pr = row(9, "main", "OPEN");
    pr["headRefOid"] = json!(sha);
    pr["statusCheckRollup"] = json!([{"name":"tests","status":"SUCCESS"}]);
    f.respond("list", json!([pr]));
    let get = |names: &[&str]| {
        pulls::for_branches(
            &cli,
            &f.service,
            None,
            names.iter().map(|n| n.to_string()).collect(),
        )
        .unwrap()
    };
    assert_eq!(
        get(&["main"])[0]
            .pull_request
            .as_ref()
            .unwrap()
            .checks
            .passed,
        1
    );
    pr["statusCheckRollup"][0]["status"] = json!("QUEUED");
    f.respond("list", json!([pr]));
    for row in get(&["main", "alias"]).into_iter().chain(get(&["main"])) {
        assert_eq!(row.pull_request.unwrap().checks.running, 1);
    }
    assert_eq!(f.calls().lines().filter(|s| *s == "list").count(), 2);
}

fn change_remote_during_auth<T: Send>(f: &Fixture, request: impl FnOnce() -> T + Send) -> T {
    f.repo.write(".git/hold-auth", "");
    std::thread::scope(|scope| {
        let pending = scope.spawn(request);
        let start = Instant::now();
        while !f.repo.exists(".git/auth-started") {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        f.repo.git(&[
            "remote",
            "set-url",
            "origin",
            "git@github.com:other/terax.git",
        ]);
        f.repo.write(".git/release-auth", "");
        pending.join().unwrap()
    })
}

#[test]
fn a_cached_list_rechecks_the_remote_after_authentication() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    let mut pr = row(9, "main", "OPEN");
    pr["headRefOid"] = json!(sha);
    f.respond("list", json!([pr]));
    let cli = f.cli();
    let read = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]);
    assert_eq!(read().unwrap()[0].pull_request.as_ref().unwrap().number, 9);
    assert_eq!(
        change_remote_during_auth(&f, read).unwrap_err().kind,
        Error::HeadChanged
    );
    assert_eq!(f.calls(), "auth\nlist\nauth\n");
}

#[test]
fn changing_only_the_remote_url_during_auth_stops_creation_before_the_write() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.track("origin", "main");
    f.repo.write(".git/create.out", "accepted");
    f.respond("list", json!([]));
    let cli = f.cli();
    let result = change_remote_during_auth(&f, || {
        pulls::create(&cli, &f.service, None, create_request())
    });
    assert_eq!(f.calls(), "auth\n");
    assert_eq!(result.unwrap_err().kind, Error::UpstreamChanged);
}

#[test]
fn a_delayed_list_cannot_follow_a_local_name_to_a_new_upstream() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    let cli = f.cli();
    let read = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]);
    for change_url in [false, true] {
        f.service.cache.clear();
        f.track("origin", "main");
        let mut original = row(9, "main", "OPEN");
        original["headRefOid"] = json!(sha);
        f.respond("list", json!([original]));
        f.repo.write(".git/hold-list", "");
        std::thread::scope(|scope| {
            let late = scope.spawn(read);
            let start = Instant::now();
            while !f.repo.exists(".git/list-started") {
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut current = row(10, "next", "OPEN");
            if change_url {
                f.repo.git(&[
                    "remote",
                    "set-url",
                    "origin",
                    "git@github.com:other/terax.git",
                ]);
                current["headRefName"] = json!("main");
                current["headRepositoryOwner"]["login"] = json!("other");
                current["url"] = json!("https://github.com/other/terax/pull/10");
            } else {
                f.track("origin", "next");
            }
            current["headRefOid"] = json!(sha);
            f.respond("list", json!([current]));
            let fresh = read();
            f.repo.write(".git/release-list", "");
            assert_eq!(fresh.unwrap()[0].pull_request.as_ref().unwrap().number, 10);
            assert_eq!(late.join().unwrap().unwrap_err().kind, Error::HeadChanged);
        });
        f.repo.git(&[
            "remote",
            "set-url",
            "origin",
            "git@github.com:org/terax.git",
        ]);
        f.track("origin", "main");
        f.respond("list", json!([]));
        assert!(read().unwrap()[0].pull_request.is_none());
        for marker in ["list-started", "release-list"] {
            std::fs::remove_file(f.repo.root.join(".git").join(marker)).unwrap();
        }
    }
}

#[test]
fn an_older_list_cannot_replace_a_newer_list_or_evict_an_explicit_refresh() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    let cli = f.cli();
    let mut pr = row(9, "main", "OPEN");
    pr["headRefOid"] = json!(sha);
    pr["statusCheckRollup"] = json!([{"name":"tests","status":"SUCCESS"}]);
    f.respond("list", json!([pr]));
    f.repo.write(".git/hold-list", "");
    let read = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]);
    std::thread::scope(|scope| {
        let late = scope.spawn(read);
        let start = Instant::now();
        while !f.repo.exists(".git/list-started") {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        pr["statusCheckRollup"][0]["status"] = json!("QUEUED");
        f.respond("list", json!([pr]));
        assert_eq!(
            read().unwrap()[0]
                .pull_request
                .as_ref()
                .unwrap()
                .checks
                .running,
            1
        );
        f.respond(
            "view",
            json!({"headRefOid":sha,"statusCheckRollup":pr["statusCheckRollup"]}),
        );
        let current = checks::for_pull_request(&cli, &f.service, None, 9, None).unwrap();
        assert_eq!(current[0].state, CheckState::Running);
        f.repo.write(".git/release-list", "");
        match late.join().unwrap() {
            Ok(rows) => assert_eq!(rows[0].pull_request.as_ref().unwrap().checks.running, 1),
            Err(error) => assert_eq!(error.kind, Error::Cancelled),
        }
    });
    f.respond("view", json!({}));
    f.respond("list", json!({}));
    assert_eq!(
        read().unwrap()[0]
            .pull_request
            .as_ref()
            .unwrap()
            .checks
            .running,
        1
    );
    let cached = checks::for_pull_request(&cli, &f.service, None, 9, Some(sha)).unwrap();
    assert_eq!(cached[0].state, CheckState::Running);
}

#[test]
fn a_late_empty_list_or_a_cached_sibling_cannot_undo_a_refresh() {
    for (cached, cold_or_evicted) in [(false, true), (true, true), (false, false), (true, false)] {
        let f = Fixture::new();
        f.remote("origin", "git@github.com:org/terax.git");
        let sha = f.track("origin", "main");
        let cli = f.cli();
        let mut pr = row(9, "main", "OPEN");
        pr["headRefOid"] = json!(sha);
        pr["statusCheckRollup"] = json!([{"name":"tests","status":"SUCCESS"}]);
        let prime = || {
            f.respond("list", json!([pr]));
            pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
        };
        if cached {
            prime();
        }
        let repos = RepositorySet::resolve(&cli, None).unwrap();
        let insert = |numbers: std::ops::Range<u32>| {
            let query = f.service.cache.query(&repos, &cli.repo.workspace);
            for number in numbers {
                query
                    .publish(cache::Snapshot::invalidate_checks(number))
                    .unwrap();
            }
        };
        if cached && cold_or_evicted {
            insert(100..227);
        }
        f.respond(
            "list",
            if cached {
                json!([row(10, "other", "OPEN")])
            } else {
                json!([])
            },
        );
        f.repo.write(".git/hold-list", "");
        std::thread::scope(|scope| {
            let late = scope.spawn(|| {
                let mut names = vec!["main".into()];
                if cached {
                    names.push("other".into());
                }
                pulls::for_branches(&cli, &f.service, None, names)
            });
            let start = Instant::now();
            while !f.repo.exists(".git/list-started") {
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(10));
            }
            if cached && cold_or_evicted {
                insert(227..228);
            }
            if !cached && !cold_or_evicted {
                prime();
            }
            let mut view = pr.clone();
            view["statusCheckRollup"][0]["status"] = json!("QUEUED");
            f.respond("view", view);
            checks::for_pull_request(&cli, &f.service, None, 9, None).unwrap();
            f.repo.write(".git/release-list", "");
            assert_eq!(late.join().unwrap().unwrap_err().kind, Error::Cancelled);
        });
        pr["statusCheckRollup"][0]["status"] = json!("QUEUED");
        f.respond("list", json!([pr]));
        let branch = pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
        assert_eq!(branch[0].pull_request.as_ref().unwrap().checks.running, 1);
    }
}

#[test]
fn an_unrelated_empty_branch_cannot_block_a_large_or_failed_check_refresh() {
    for failed in [false, true] {
        let f = Fixture::new();
        f.remote("origin", "git@github.com:org/terax.git");
        let sha = f.track("origin", "main");
        let cli = f.cli();
        let read =
            |name: &str| pulls::for_branches(&cli, &f.service, None, vec![name.into()]).unwrap();
        let mut pr = row(9, "main", "OPEN");
        pr["headRefOid"] = json!(sha);
        pr["statusCheckRollup"] = json!([{"name":"tests","status":"SUCCESS"}]);
        f.respond("list", json!([pr]));
        assert_eq!(
            read("main")[0].pull_request.as_ref().unwrap().checks.passed,
            1
        );
        f.respond("view", pr.clone());
        checks::for_pull_request(&cli, &f.service, None, 9, None).unwrap();
        f.respond("list", json!([]));
        let link = format!("https://example.org/{}", "a".repeat(400));
        let rows: Vec<_> = (0..90)
            .map(|i| json!({"name":format!("job-{i}"),"status":"QUEUED","detailsUrl":link}))
            .collect();
        pr["statusCheckRollup"] = json!(rows);
        f.respond("view", if failed { json!({}) } else { pr.clone() });
        f.repo.write(".git/hold-view", "");
        std::thread::scope(|scope| {
            let refresh = scope.spawn(|| checks::for_pull_request(&cli, &f.service, None, 9, None));
            let start = Instant::now();
            while !f.repo.exists(".git/view-started") {
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(read("other")[0].pull_request.is_none());
            f.repo.write(".git/release-view", "");
            let current = refresh.join().unwrap();
            if failed {
                assert_eq!(current.unwrap_err().kind, Error::InvalidJson);
            } else {
                assert_eq!(current.unwrap().len(), 90);
            }
        });
        f.respond("view", json!({}));
        assert_eq!(
            checks::for_pull_request(&cli, &f.service, None, 9, Some(sha))
                .unwrap_err()
                .kind,
            Error::InvalidJson
        );
        f.respond("list", json!([pr]));
        assert_eq!(
            read("main")[0]
                .pull_request
                .as_ref()
                .unwrap()
                .checks
                .running,
            90
        );
    }
}

#[test]
fn check_refresh_distinguishes_empty_results_for_same_named_fork_branches() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    let cli = f.cli();
    let read = || pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
    f.respond("list", json!([]));
    assert!(read()[0].pull_request.is_none());

    let mut pr = row(9, "main", "OPEN");
    pr["headRefOid"] = json!(sha);
    let mut fork = row(10, "main", "OPEN");
    fork["headRepositoryOwner"]["login"] = json!("alice");
    f.respond("view", fork);
    checks::for_pull_request(&cli, &f.service, None, 10, None).unwrap();
    let args = f.args("view");
    let fields = args.windows(2).find(|a| a[0] == "--json").unwrap()[1]
        .split(',')
        .collect::<Vec<_>>();
    for field in ["headRefName", "headRepositoryOwner", "headRepository"] {
        assert!(fields.contains(&field));
    }
    f.respond("list", json!([pr]));
    assert!(read()[0].pull_request.is_none());
    f.respond("view", pr);
    checks::for_pull_request(&cli, &f.service, None, 9, None).unwrap();
    assert_eq!(read()[0].pull_request.as_ref().unwrap().number, 9);
    assert_eq!(f.calls().lines().filter(|line| *line == "list").count(), 2);
}

#[test]
fn check_refresh_replaces_both_cached_views_of_the_same_commit() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let sha = f.track("origin", "main");
    let cli = f.cli();
    let prepare = |state: &str| {
        let rows = json!([{"name":"tests","status":state}]);
        let mut pr = row(9, "main", "OPEN");
        pr["headRefOid"] = json!(sha);
        pr["statusCheckRollup"] = rows.clone();
        f.respond("list", json!([pr]));
        f.respond("view", json!({"headRefOid":sha,"statusCheckRollup":rows}));
    };
    let summary = || {
        let branches = pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
        branches[0].pull_request.as_ref().unwrap().checks.clone()
    };
    let details = |head| checks::for_pull_request(&cli, &f.service, None, 9, head);
    prepare("SUCCESS");
    assert_eq!(summary().passed, 1);
    assert_eq!(
        details(Some(sha.clone())).unwrap()[0].state,
        CheckState::Passed
    );
    prepare("QUEUED");
    assert_eq!(details(None).unwrap()[0].state, CheckState::Running);
    assert_eq!(summary().running, 1);
    assert_eq!(
        details(Some(sha.clone())).unwrap()[0].state,
        CheckState::Running
    );
    f.respond("view", json!({}));
    assert_eq!(details(None).unwrap_err().kind, Error::InvalidJson);
    assert_eq!(
        details(Some(sha.clone())).unwrap_err().kind,
        Error::InvalidJson
    );
    prepare("FAILURE");
    assert_eq!(
        details(Some(sha.clone())).unwrap()[0].state,
        CheckState::Failed
    );
    prepare("QUEUED");
    assert_eq!(summary().running, 1);
    assert_eq!(
        details(Some(sha.clone())).unwrap()[0].state,
        CheckState::Running
    );
}

#[test]
fn check_pages_validate_the_live_pull_head_and_cursor_progress() {
    let f = Fixture::new();
    let cli = f.cli();
    let base = repository(HOST, "org");
    let rows = json!([{"name":"unit","status":"SUCCESS"},{"name":"unit","status":"QUEUED"}]);
    f.respond("view", json!({"headRefOid":SHA,"statusCheckRollup":rows}));
    let fetch = || checks::fetch(&cli, &base, 7, Some(SHA));
    f.respond("checks", json!([page(SHA, json!([]), false)]));
    assert_eq!(fetch().unwrap_err().kind, Error::InvalidJson);
    let first = page(SHA, rows.clone(), true);
    let mut last = page(SHA, rows.clone(), false);
    last["data"]["repository"]["pullRequest"]["headRefOid"] = json!("c".repeat(40));
    f.respond("checks", json!([first, last]));
    assert_eq!(fetch().unwrap_err().kind, Error::HeadChanged);
    let last = page(SHA, rows, false);
    f.respond("checks", json!([first, first, last]));
    assert_eq!(fetch().unwrap_err().kind, Error::InvalidJson);
    let mut repeated = last.clone();
    repeated["data"]["repository"]["object"]["statusCheckRollup"]["contexts"]["pageInfo"]
        ["endCursor"] = json!("next");
    f.respond("checks", json!([first, repeated]));
    assert_eq!(fetch().unwrap_err().kind, Error::InvalidJson);
    f.respond("checks", json!([first, page(SHA, json!([]), false)]));
    assert_eq!(fetch().unwrap_err().kind, Error::InvalidJson);
    let mut incomplete = first;
    incomplete["data"]["repository"]["object"]["statusCheckRollup"]["contexts"]["pageInfo"]
        ["endCursor"] = Value::Null;
    f.respond("checks", json!([incomplete, last]));
    assert_eq!(fetch().unwrap_err().kind, Error::InvalidJson);
    let mut partial = last;
    partial["errors"] = json!([{"type":"NOT_FOUND"}]);
    f.respond("checks", json!([partial]));
    assert_eq!(fetch().unwrap_err().kind, Error::InvalidJson);
}

#[test]
fn a_retry_replaces_the_old_attempt_and_keeps_each_same_named_job() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let job = |attempt: u32, start: Option<&str>, conclusion: Option<&str>| {
        json!({
            "name":"unit","status":if conclusion.is_some() { "COMPLETED" } else { "QUEUED" },
            "conclusion":conclusion,"startedAt":start,
            "checkSuite":{"createdAt":"2026-01-01T10:00:00Z","app":{"id":"app"},
              "workflowRun":{"event":"push","workflow":{"id":"unit"},"runNumber":17,"runAttempt":attempt}}
        })
    };
    let success = job(1, Some("2026-01-01T10:01:00Z"), Some("SUCCESS"));
    let queued = job(2, None, None);
    let mut pr = row(9, "main", "OPEN");
    pr["statusCheckRollup"] = json!([success, queued]);
    f.respond("list", json!([pr]));
    f.respond(
        "checks",
        json!([page(SHA, json!([success, success, queued]), false)]),
    );
    let cli = f.cli();
    let branches = pulls::for_branches(&cli, &f.service, None, vec!["main".into()]).unwrap();
    let counts = &branches[0].pull_request.as_ref().unwrap().checks;
    assert_eq!((counts.failed, counts.skipped), (0, 0));
    assert_eq!((counts.running, counts.passed), (1, 2));
    let passed = job(2, Some("2026-01-01T10:04:00Z"), Some("SUCCESS"));
    let failed = job(2, Some("2026-01-01T10:03:00Z"), Some("FAILURE"));
    let cancelled = job(1, Some("2026-01-01T10:02:00Z"), Some("CANCELLED"));
    f.respond(
        "view",
        json!({"headRefOid":SHA,"statusCheckRollup":[passed, failed, cancelled]}),
    );
    f.respond(
        "checks",
        json!([page(
            SHA,
            json!([failed, passed, cancelled, success]),
            false
        )]),
    );
    let details = checks::for_pull_request(&cli, &f.service, None, 9, Some(SHA.into())).unwrap();
    assert_eq!(details.len(), 2);
    assert_eq!(details[0].state, CheckState::Failed);
    assert_eq!(details[1].state, CheckState::Passed);
    let updated = pulls::for_branches(
        &cli,
        &PullRequestService::default(),
        None,
        vec!["main".into()],
    )
    .unwrap();
    let counts = &updated[0].pull_request.as_ref().unwrap().checks;
    assert_eq!((counts.failed, counts.passed, counts.running), (1, 1, 0));
}

#[test]
fn longest_url_rewrite_wins_and_embedded_logins_are_excluded() {
    let f = Fixture::new();
    f.remote("origin", "work:org/terax.git");
    f.repo.git(&[
        "config",
        "url.https://elsewhere.invalid/.insteadOf",
        "work:",
    ]);
    f.repo.git(&[
        "config",
        "url.https://github.com/org/.insteadOf",
        "work:org/",
    ]);
    let cli = f.cli();
    assert_eq!(
        status(&cli, None).unwrap(),
        PullRequestStatus::Ready {
            repository: repository(HOST, "org")
        }
    );
    assert!(f.args("auth").windows(2).any(|p| p == ["--hostname", HOST]));
    f.repo
        .git(&["remote", "set-url", "origin", "private:org/terax.git"]);
    f.repo.git(&[
        "config",
        "url.https://user@github.com/.insteadOf",
        "private:",
    ]);
    assert_eq!(
        status(&cli, None).unwrap(),
        PullRequestStatus::NoGithubRemote
    );
}

#[test]
fn repeated_rewrite_sections_keep_gits_first_base_on_equal_prefixes() {
    let f = Fixture::new();
    f.remote("origin", "work:org/terax.git");
    f.repo.write(
        ".git/extra",
        r#"[url "https://github.com/"]
    insteadOf = other:
[url "https://elsewhere.invalid/"]
    insteadOf = work:
[url "https://github.com/"]
    insteadOf = work:
"#,
    );
    f.repo.git(&["config", "include.path", "extra"]);
    assert_eq!(
        f.repo.git(&["remote", "get-url", "origin"]).trim(),
        "https://github.com/org/terax.git"
    );
    assert_eq!(
        status(&f.cli(), None).unwrap(),
        PullRequestStatus::Ready {
            repository: repository(HOST, "org")
        }
    );
}

#[test]
fn a_hidden_rewrite_cannot_fall_back_to_a_shorter_github_url() {
    let f = Fixture::new();
    f.remote("origin", "work:org/terax.git");
    f.repo
        .git(&["config", "url.https://github.com/.insteadOf", "work:"]);
    f.repo.git(&[
        "config",
        "url.https://user@elsewhere.invalid/.insteadOf",
        "work:org/",
    ]);
    let cli = f.cli();
    assert_eq!(
        status(&cli, None).unwrap(),
        PullRequestStatus::NoGithubRemote
    );
    assert!(!f.repo.exists(".git/calls"));

    f.repo.git(&[
        "config",
        "url.git@github.com:org/tera.insteadOf",
        "work:org/tera",
    ]);
    assert_eq!(
        status(&cli, None).unwrap(),
        PullRequestStatus::Ready {
            repository: repository(HOST, "org")
        }
    );
}

#[test]
fn private_rewrites_respect_literal_prefixes_and_public_ssh_addresses() {
    let f = Fixture::new();
    f.remote("origin", "team.+[a]:org/terax.git");
    f.repo.git(&["config", "include.path", "aliases"]);
    for (base, visible) in [
        ("abc@elsewhere.invalid:org/", false),
        ("ssh://gix@elsewhere.invalid/org/", false),
        ("git@github.com:org/?", false),
        ("ssh://git@github.com/org/#", false),
        ("git@github.com:org/", true),
        ("ssh://git@github.com/org/", true),
    ] {
        f.repo.write(
            ".git/aliases",
            &format!(
                "[url \"https://github.com/\"]\n insteadOf = team.+[a]:\n\
                 [url \"{base}\"]\n insteadOf = team.+[a]:org/\n\
                 [url \"https://other@elsewhere.invalid/\"]\n insteadOf = team.+[a]:org/unrelated\n"
            ),
        );
        assert_eq!(
            matches!(
                status(&f.cli(), None).unwrap(),
                PullRequestStatus::Ready { .. }
            ),
            visible,
            "{base}"
        );
    }
}

#[test]
fn a_missing_fetch_url_value_is_not_silently_skipped() {
    let f = Fixture::new();
    f.repo.write(
        ".git/extra",
        "[remote \"origin\"]\n url\n url = https://github.com/org/terax.git\n",
    );
    f.repo.git(&["config", "include.path", "extra"]);
    assert_eq!(
        status(&f.cli(), None).unwrap_err().kind,
        PullRequestErrorKind::Git
    );
    assert!(!f.repo.exists(".git/calls"));
}

#[test]
fn a_conflicting_remote_alone_never_selects_one_of_its_urls() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.repo.git(&[
        "config",
        "--add",
        "remote.origin.url",
        "git@github.com:other/terax.git",
    ]);
    assert_eq!(
        status(&f.cli(), None).unwrap_err().kind,
        PullRequestErrorKind::UpstreamChanged
    );
    assert!(!f.repo.exists(".git/calls"));
}

#[test]
fn a_second_url_cannot_replace_the_tracking_remotes_fetch_url() {
    let f = Fixture::new();
    f.remote("upstream", "https://github.com/org/terax.git");
    f.remote("origin", "https://gitlab.com/alice/terax.git");
    f.track("origin", "main");
    let cli = f.cli();
    let base = repository(HOST, "org");
    for first in [
        "https://gitlab.com/alice/terax.git",
        "https://user@github.com/alice/terax.git",
        "../local-mirror",
        "git@github.com:other/terax.git",
    ] {
        f.repo
            .git(&["config", "--replace-all", "remote.origin.url", first]);
        f.repo.git(&[
            "config",
            "--add",
            "remote.origin.url",
            "git@github.com:alice/terax.git",
        ]);
        let rows = pulls::for_branches(&cli, &f.service, Some(&base), vec!["main".into()]).unwrap();
        assert!(rows[0].pull_request.is_none());
        assert_eq!(
            pulls::create(&cli, &f.service, Some(&base), create_request())
                .unwrap_err()
                .kind,
            PullRequestErrorKind::UpstreamChanged
        );
        assert!(f.calls().lines().all(|c| c == "auth"));
    }

    f.repo.git(&[
        "config",
        "--replace-all",
        "remote.origin.url",
        "https://github.com/Alice/Terax",
    ]);
    f.repo.git(&[
        "config",
        "--add",
        "remote.origin.url",
        "git@github.com:alice/terax.git",
    ]);
    let repos = RepositorySet::resolve(&cli, Some(&base)).unwrap();
    assert_eq!(repos.head("origin").unwrap(), &repository(HOST, "alice"));
}

#[test]
fn a_refresh_window_stops_before_any_command_that_may_rotate_credentials() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.track("origin", "main");
    let cli = f.cli();
    for expiry in [Value::Null, json!("2000-01-01T00:00:00Z")] {
        f.respond(
            "auth",
            json!({"hosts":{HOST:[{"active":true,"login":"alice","state":"success",
            "refreshable":true,"expiresAt":expiry}]}}),
        );
        assert_eq!(
            status(&cli, None).unwrap(),
            PullRequestStatus::RefreshRequired
        );
        assert_eq!(
            pulls::for_branches(&cli, &f.service, None, vec!["main".into()])
                .unwrap_err()
                .kind,
            Error::RefreshRequired
        );
        assert_eq!(
            checks::for_pull_request(&cli, &f.service, None, 1, None)
                .unwrap_err()
                .kind,
            Error::RefreshRequired
        );
        assert_eq!(
            pulls::create(&cli, &f.service, None, create_request())
                .unwrap_err()
                .kind,
            Error::RefreshRequired
        );
    }
    assert!(f.calls().lines().all(|c| c == "auth"));
    f.respond(
        "auth",
        json!({"hosts":{HOST:[{"active":true,"login":"alice","state":"success",
        "refreshable":true,"expiresAt":"2099-01-01T00:00:00Z"}]}}),
    );
    assert!(matches!(
        status(&cli, None).unwrap(),
        PullRequestStatus::Ready { .. }
    ));
}

#[test]
fn environment_auth_does_not_depend_on_the_expiry_of_an_inactive_login() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let stored = json!({"active":false,"login":"bob","state":"success",
        "refreshable":true,"expiresAt":"2020-01-01T00:00:00Z"});
    f.respond("list", json!([]));
    for source in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ] {
        let active = json!({"active":true,"login":"alice","state":"success","tokenSource":source});
        f.respond("auth", json!({"hosts":{HOST:[active, stored]}}));
        pulls::for_branches(&f.cli(), &f.service, None, vec!["main".into()]).unwrap();
    }
    assert!(f.args("auth").iter().any(|arg| arg.contains("tokenSource")));
    assert!(f.calls().lines().any(|c| c == "list"));
    let keyring = json!({"active":true,"login":"alice","state":"success","tokenSource":"keyring"});
    f.respond("auth", json!({"hosts":{HOST:[keyring, stored]}}));
    assert_eq!(
        status(&f.cli(), None).unwrap(),
        PullRequestStatus::RefreshRequired
    );
}

#[test]
fn switching_to_an_expiring_account_after_preflight_never_reaches_a_pr_command() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    let active = json!({"active":true,"login":"alice","state":"success"});
    let expiring = json!({"active":false,"login":"bob","state":"success",
        "refreshable":true,"expiresAt":"2020-01-01T00:00:00Z"});
    f.respond("auth", json!({"hosts":{HOST:[active, expiring]}}));
    let mut switched = expiring.clone();
    switched["active"] = json!(true);
    f.repo.write(
        ".git/switch-after-auth",
        &json!({"hosts":{HOST:[switched]}}).to_string(),
    );
    let result = pulls::for_branches(&f.cli(), &f.service, None, vec!["main".into()]);
    assert_eq!(result.unwrap_err().kind, Error::RefreshRequired);
    assert_eq!(f.calls(), "auth\n");
    f.respond(
        "auth",
        json!({"hosts":{HOST:[active],"other.example":[expiring]}}),
    );
    assert!(matches!(
        status(&f.cli(), None).unwrap(),
        PullRequestStatus::Ready { .. }
    ));
}

#[test]
fn an_upstream_that_moves_during_auth_stops_creation() {
    let f = Fixture::new();
    f.remote("origin", "git@github.com:org/terax.git");
    f.track("origin", "main");
    f.repo.git(&["checkout", "-qb", "newer"]);
    f.repo.write("b", "remote change");
    f.repo.commit_all("new upstream tip");
    f.repo.write(
        ".git/fetch-during-auth",
        &f.repo.git(&["rev-parse", "HEAD"]),
    );
    f.repo.git(&["checkout", "-q", "main"]);
    let err = pulls::create(&f.cli(), &f.service, None, create_request()).unwrap_err();
    assert_eq!(err.kind, Error::UpstreamChanged);
    assert_eq!(f.calls(), "auth\n");
}

#[test]
fn organization_fork_is_identified_by_repository_id() {
    let f = Fixture::new();
    f.remote("upstream", "git@github.com:org/terax.git");
    f.remote("origin", "git@github.com:org/terax-fork.git");
    let sha = f.track("origin", "topic");
    let base = repository(HOST, "org");
    f.respond("repos",json!({"data":{"base":{"id":"base"},"fork":{"id":"fork","owner":{"__typename":"Organization"}}}}));
    let mut created = row(21, "topic", "OPEN");
    created["headRepository"]["name"] = json!("terax-fork");
    created["headRefOid"] = json!(sha);
    f.respond(
        "mutation",
        json!({"data":{"createPullRequest":{"pullRequest":created}}}),
    );
    let create = || pulls::create(&f.cli(), &f.service, Some(&base), create_request());
    assert!(matches!(
        create().unwrap(),
        CreatePullRequestResult::Created { number: 21, .. }
    ));
    assert_eq!(f.calls(), "auth\nrepos\nmutation\n");
    let args = f.args("mutation");
    assert!(args.windows(2).any(|p| p == ["--hostname", HOST]));
    assert!(!args.iter().any(|a| a.contains(BODY)));
    let input: Value = serde_json::from_str(&f.repo.read(".git/mutation.json")).unwrap();
    let pr = &input["variables"]["input"];
    assert_eq!(pr["repositoryId"], "base");
    assert_eq!(pr["headRepositoryId"], "fork");
    assert_eq!(pr["headRefName"], "topic");
    assert_eq!(pr["body"], BODY);
    assert_eq!(pr["title"], TITLE);
    assert_eq!(pr["draft"], true);
    created["headRepository"]["name"] = json!("wrong");
    f.respond(
        "mutation",
        json!({"data":{"createPullRequest":{"pullRequest":created}}}),
    );
    assert_eq!(create().unwrap_err().kind, Error::CreateUnconfirmed);
}

#[tokio::test]
async fn caller_can_leave_while_the_login_shell_is_stuck() {
    let service = PullRequestService::default();
    for cancel in [true, false] {
        let request = service.start("main", "lookup").unwrap();
        let (ready, started) = tokio::sync::oneshot::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        let lookup = login_path(
            &request,
            Instant::now() + Duration::from_millis(300),
            move || {
                let _ = ready.send(());
                let _ = wait.recv_timeout(Duration::from_secs(5));
                Gh::new("gh", None)
            },
        );
        let (result, _) = tokio::join!(lookup, async {
            started.await.unwrap();
            if cancel {
                service.cancel_window("main");
            }
        });
        if cancel {
            let retry = service.start("main", "retry").unwrap();
            let blocked = login_path(&retry, Instant::now() + Duration::from_millis(50), || {
                panic!("a second resolver started while the cancelled one still held its slot");
            })
            .await;
            assert_eq!(blocked.unwrap_err().kind, Error::TimedOut);
        }
        finish.send(()).unwrap();
        assert_eq!(
            result.unwrap_err().kind,
            if cancel {
                Error::Cancelled
            } else {
                Error::TimedOut
            }
        );
    }
}

#[cfg(unix)]
#[test]
fn gui_launch_finds_gh_and_passes_the_login_path_to_git() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    const BIN: &str = "TERAX_TEST_LOGIN_BIN";
    if let Some(bin) = std::env::var_os(BIN) {
        let root = PathBuf::from(bin);
        let registry = WorkspaceRegistry::default();
        registry.authorize(&root).unwrap();
        let context = PullRequestContext {
            request_id: "lookup".into(),
            repo_root: root.to_string_lossy().into_owned(),
            workspace: None,
            repository: None,
        };
        let cancelled = watch::channel(false).1;
        let cli = Cli::open(
            &registry,
            &context,
            &cancelled,
            Gh::resolve(),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        let marker: Value = cli.json(&["pr", "view", "1"], "number").unwrap();
        assert_eq!(marker["number"], 42);
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap().join("brew bin");
    fs::create_dir(&dir).unwrap();
    for (name, body) in [
        ("shell", r#"export PATH="$TERAX_TEST_LOGIN_BIN"; exec /bin/sh -c "$3""#),
        ("gh", "exec git probe"),
        ("git", "if [ \"$1\" = probe ]; then printf '{\"number\":42}'; else printf '%s\\n' \"$PWD\"; fi"),
    ] {
        let file = dir.join(name);
        fs::write(&file,format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(file,fs::Permissions::from_mode(0o755)).unwrap();
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .arg("gui_launch_finds_gh_and_passes_the_login_path_to_git")
        .env(BIN, &dir)
        .env("PATH", "/no-user-tools")
        .env("SHELL", dir.join("shell"))
        .status()
        .unwrap();
    assert!(status.success());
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
