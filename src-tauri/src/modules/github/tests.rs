#[cfg(unix)]
use serde_json::{json, Value};

use super::diff::read_diff;
use super::repository::{from_remote, from_url};
use super::*;
use crate::modules::git::diff::FileStatus;

#[cfg(unix)]
const HEAD: &str = "6159473a772b084bf46af8c1f55017fa707520ed";
#[cfg(unix)]
const BASE: &str = "ce649c732656aac66d7ac73d94250449e9ccbad8";

fn repo() -> GithubRepo {
    GithubRepo {
        host: "github.com".into(),
        owner: "crynta".into(),
        name: "terax-ai".into(),
    }
}

#[test]
fn the_address_of_a_repository_names_its_host_and_owner() {
    assert_eq!(from_url("https://github.com/crynta/terax-ai"), Some(repo()));
    let own = from_url("https://git.Example.com:8443/team/app/pull/3").unwrap();
    assert_eq!(own.host, "git.example.com:8443");
    assert_eq!(own.name, "app");
    for bad in ["https://github.com/", "https://github.com/-x/y", "nothing"] {
        assert_eq!(from_url(bad), None, "{bad}");
    }
}

#[test]
fn only_a_repository_address_identifies_a_published_branch() {
    let remote = from_remote("git@github.com:team/demo.git").unwrap();
    assert_eq!(remote, from_remote("https://github.com/team/demo").unwrap());
    assert_eq!(
        remote,
        from_remote("ssh://git@ssh.github.com:443/team/demo.git").unwrap()
    );
    for bad in [
        "https://github.com/team/demo/pull/1",
        "https://github.com/team/demo?query",
        "local",
    ] {
        assert!(from_remote(bad).is_none());
    }
}

#[test]
fn a_diff_lists_every_kind_of_file() {
    let found = read_diff(
        b"diff --git a/new.txt b/new.txt\n\
new file mode 100644\n\
index 0000000000..e69de29bb2\n\
diff --git a/old name.txt b/new name.txt\n\
similarity index 100%\n\
rename from old name.txt\n\
rename to new name.txt\n\
diff --git a/logo.png b/logo.png\n\
index 1111111..2222222 100644\n\
Binary files a/logo.png and b/logo.png differ\n\
diff --git a/run.sh b/run.sh\n\
old mode 100644\n\
new mode 100755\n\
diff --git a/lib/a.rs b/lib/a.rs\n\
index aaaaaaa..bbbbbbb 100644\n\
--- a/lib/a.rs\n\
+++ b/lib/a.rs\n\
@@ -1,2 +1,2 @@ fn main\n\
-one\n\
+two\n\
\x20same\n\
diff --git \"a/\\303\\251.txt\" \"b/\\303\\251.txt\"\n\
deleted file mode 100644\n\
index ccccccc..0000000\n\
--- \"a/\\303\\251.txt\"\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-gone\n",
    );
    let seen: Vec<_> = found
        .files
        .iter()
        .map(|file| {
            let s = &file.summary;
            (s.path.as_str(), s.status, s.added, s.removed)
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("new.txt", FileStatus::Added, 0, 0),
            ("new name.txt", FileStatus::Renamed, 0, 0),
            ("logo.png", FileStatus::Modified, 0, 0),
            ("run.sh", FileStatus::Modified, 0, 0),
            ("lib/a.rs", FileStatus::Modified, 1, 1),
            ("é.txt", FileStatus::Deleted, 0, 1),
        ]
    );
    assert_eq!(
        found.files[1].summary.old_path.as_deref(),
        Some("old name.txt")
    );
    assert!(found.files[2].summary.binary);
    assert_eq!(found.files[4].before, "aaaaaaa");
    assert_eq!(found.files[4].after, "bbbbbbb");
    assert_eq!(found.patches[4].hunks.len(), 1);
    assert!(!found.truncated);
}

/// A `gh` that answers from files and writes down what it was asked.
#[cfg(unix)]
mod with_gh {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::modules::git::testutil::TestRepo;
    use crate::modules::workspace::WorkspaceEnv;

    struct Fake {
        dir: tempfile::TempDir,
        github: Github,
    }

    impl Fake {
        /// `script` sees the arguments of one call as `$*`.
        fn new(script: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("gh");
            let text = format!(
                "#!/bin/sh\ncd '{}' || exit 9\nprintf '%s\\n' \"$*\" >> asked\n{script}\n",
                dir.path().display()
            );
            std::fs::write(&program, text).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let github = Github {
                program: Some(program),
                ..Github::default()
            };
            Self { dir, github }
        }

        fn answer(self, name: &str, value: &Value) -> Self {
            std::fs::write(self.dir.path().join(name), value.to_string()).unwrap();
            self
        }

        fn asked(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.path().join("asked"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }
    }

    fn run(name: &str, conclusion: &str, suite: &str, start: &str, end: &str) -> Value {
        json!({
            "__typename": "CheckRun", "name": name, "status": "COMPLETED",
            "conclusion": conclusion, "startedAt": start, "completedAt": end,
            "detailsUrl": "https://github.com/x", "checkSuite": {
                "id": suite,
                "workflowRun": { "event": "pull_request", "workflow": { "name": "CI" } }
            }
        })
    }

    fn page(overall: &str, nodes: Vec<Value>, next: Option<&str>) -> Value {
        json!({ "nodes": [{ "commit": { "oid": HEAD, "statusCheckRollup": {
            "state": overall,
            "contexts": {
                "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next },
                "nodes": nodes
            }
        } } }] })
    }

    fn pull(change: impl FnOnce(&mut Value)) -> Value {
        let mut value = json!({ "data": { "repository": {
            "viewerPermission": "WRITE",
            "mergeCommitAllowed": false,
            "squashMergeAllowed": true,
            "rebaseMergeAllowed": true,
            "viewerDefaultMergeMethod": "REBASE",
            "issueOrPullRequest": {
                "__typename": "PullRequest", "number": 1731, "title": "fix: it",
                "url": "https://github.com/crynta/terax-ai/pull/1731",
                "state": "OPEN", "isDraft": false, "body": "Text",
                "createdAt": "2026-12-21T10:08:35Z", "author": { "login": "mydd7" },
                "baseRefName": "main", "headRefName": "fix/it",
                "baseRefOid": BASE, "headRefOid": HEAD,
                "isCrossRepository": true, "headRepositoryOwner": { "login": "mydd7" },
                "additions": 5, "deletions": 2, "changedFiles": 1,
                "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
                "isInMergeQueue": false,
                "commits": page("SUCCESS", vec![run("a", "SUCCESS", "1", "1", "2")], None)
            }
        } } });
        change(&mut value["data"]["repository"]);
        value
    }

    fn item(fake: &Fake) -> GithubItem {
        fake.github.item(&repo(), 1731, None).unwrap()
    }

    fn checks(overall: &str, nodes: Vec<Value>) -> Vec<(String, GithubCheckState)> {
        let fake = Fake::new("cat item").answer(
            "item",
            &pull(|r| r["issueOrPullRequest"]["commits"] = page(overall, nodes, None)),
        );
        let checks = item(&fake).pull.unwrap().checks.unwrap();
        checks.list.into_iter().map(|c| (c.name, c.state)).collect()
    }

    #[test]
    fn a_pull_request_is_read_in_one_call() {
        let fake = Fake::new("cat item").answer("item", &pull(|_| {}));
        let item = item(&fake);
        assert_eq!(item.state, GithubState::Open);
        let pull = item.pull.unwrap();
        assert_eq!(pull.from.as_deref(), Some("mydd7"));
        assert_eq!(pull.mergeable, Mergeable::Yes);
        assert!(pull.allowed);
        assert_eq!(pull.methods, [MergeMethod::Rebase, MergeMethod::Squash]);
        assert_eq!(pull.checks.unwrap().state, GithubCheckState::Passed);
        let asked = fake.asked();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].starts_with("api graphql --hostname github.com"));
        assert!(asked[0].ends_with("-f owner=crynta -f name=terax-ai -F number=1731"));
    }

    #[test]
    fn an_issue_has_its_comments_and_no_diff() {
        let issue = json!({ "data": { "repository": { "issueOrPullRequest": {
            "__typename": "Issue", "number": 7, "title": "It breaks",
            "url": "https://github.com/crynta/terax-ai/issues/7",
            "state": "CLOSED", "stateReason": "NOT_PLANNED", "body": "How",
            "createdAt": "2026-12-01T00:00:00Z", "author": null,
            "comments": { "totalCount": 42, "nodes": [
                { "author": { "login": "a" }, "body": "Same", "createdAt": "2026-12-02T00:00:00Z" }
            ] }
        } } } });
        let fake = Fake::new("cat item").answer("item", &issue);
        let item = fake.github.item(&repo(), 7, None).unwrap();
        assert_eq!(item.state, GithubState::NotPlanned);
        assert_eq!(item.author, "ghost");
        assert!(item.pull.is_none());
        assert_eq!(item.comments[0].body, "Same");
        assert_eq!(item.earlier, 41);
    }

    #[test]
    fn a_rerun_takes_the_place_of_the_run_before() {
        let old = run(
            "test",
            "FAILURE",
            "1",
            "2026-01-01T10:00",
            "2026-01-01T10:05",
        );
        let new = run(
            "test",
            "SUCCESS",
            "1",
            "2026-01-01T11:00",
            "2026-01-01T11:05",
        );
        assert_eq!(
            checks("SUCCESS", vec![new, old]),
            [("test".into(), GithubCheckState::Passed)]
        );
    }

    #[test]
    fn two_jobs_with_one_name_do_not_hide_each_other() {
        let one = run(
            "test",
            "FAILURE",
            "1",
            "2026-01-01T10:00",
            "2026-01-01T10:05",
        );
        let two = run(
            "test",
            "SUCCESS",
            "1",
            "2026-01-01T10:01",
            "2026-01-01T10:06",
        );
        assert_eq!(checks("FAILURE", vec![one, two]).len(), 2);
        // One after the other looks like a rerun, but GitHub still says failed.
        let one = run(
            "test",
            "FAILURE",
            "1",
            "2026-01-01T10:00",
            "2026-01-01T10:05",
        );
        let two = run(
            "test",
            "SUCCESS",
            "1",
            "2026-01-01T10:06",
            "2026-01-01T10:07",
        );
        assert_eq!(
            checks("FAILURE", vec![two, one])[0],
            ("test".into(), GithubCheckState::Failed)
        );
    }

    #[test]
    fn every_way_to_end_is_read_and_failed_ones_come_first() {
        let mut waiting = run("e", "", "1", "", "");
        waiting["status"] = "QUEUED".into();
        let status = json!({ "__typename": "StatusContext", "context": "deploy",
            "state": "PENDING", "targetUrl": "javascript:alert(1)" });
        let found = checks(
            "FAILURE",
            vec![
                run("a", "SUCCESS", "1", "", ""),
                run("b", "SKIPPED", "1", "", ""),
                run("c", "TIMED_OUT", "1", "", ""),
                run("d", "CANCELLED", "1", "", ""),
                waiting,
                status,
            ],
        );
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["c", "d", "deploy", "e", "a", "b"]);
    }

    #[test]
    fn more_than_a_hundred_checks_are_read_page_by_page() {
        let first = page(
            "SUCCESS",
            vec![run("a", "SUCCESS", "1", "", "")],
            Some("NEXT"),
        );
        let second = page("SUCCESS", vec![run("b", "SUCCESS", "1", "", "")], None);
        let fake = Fake::new("case \"$*\" in *after=NEXT*) cat more;; *) cat item;; esac")
            .answer(
                "item",
                &pull(|r| r["issueOrPullRequest"]["commits"] = first),
            )
            .answer(
                "more",
                &json!({ "data": { "repository": { "pullRequest": { "commits": second } } } }),
            );
        let checks = item(&fake).pull.unwrap().checks.unwrap();
        assert_eq!(checks.list.len(), 2);
        assert!(!checks.cut);
    }

    #[test]
    fn refreshing_checks_reads_only_the_requested_head_on_every_page() {
        let response = |head: &str, next| {
            json!({"data":{"repository":{"pullRequest":{
                "headRefOid": head,
                "commits": page("SUCCESS",vec![run("test","SUCCESS","1","","")],next)
            }}}})
        };
        let fake = Fake::new("case \"$*\" in *after=NEXT*) cat more;; *) cat first;; esac")
            .answer("first", &response(HEAD, Some("NEXT")))
            .answer("more", &response(HEAD, None));
        let refresh = |fake: &Fake, head: &str| fake.github.pull_checks(&repo(), 2, head, None);
        assert_eq!(refresh(&fake, "bad").unwrap_err(), GithubProblem::NotFound);
        assert!(fake.asked().is_empty());
        let checks = refresh(&fake, HEAD).unwrap().unwrap();
        assert_eq!(checks.list.len(), 2);
        assert!(!checks.cut);
        let asked = fake.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked
            .iter()
            .all(|args| args.contains("headRefOid") && !args.contains("body")));
        assert_eq!(refresh(&fake, BASE).unwrap_err(), GithubProblem::Moved);
        let fake = fake.answer("more", &response(BASE, None));
        assert_eq!(refresh(&fake, HEAD).unwrap_err(), GithubProblem::Moved);
    }

    fn published() -> (TestRepo, GithubCreate) {
        let folder = TestRepo::new();
        folder.git(&["branch", "-m", "local"]);
        folder.git(&["remote", "add", "origin", "alias:team/demo.git"]);
        folder.git(&["config", "url.https://github.com/.insteadOf", "alias:"]);
        folder.git(&[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/published/*",
        ]);
        folder.git(&["update-ref", "refs/remotes/published/feature/work", "HEAD"]);
        folder.git(&["config", "branch.local.remote", "origin"]);
        folder.git(&["config", "branch.local.merge", "refs/heads/feature/work"]);
        let request = GithubCreate {
            branch: "local".into(),
            head_sha: folder.git(&["rev-parse", "HEAD"]).trim().into(),
            base: "main".into(),
            title: "--title is text".into(),
            body: "@file\nSecond line".into(),
            draft: true,
        };
        (folder, request)
    }

    fn preparing(request: &GithubCreate, rows: Vec<Value>) -> Value {
        json!({"data":{
            "repository":{"id":"BASE","nameWithOwner":format!("{}/{}",repo().owner,repo().name),
                "pullRequests":{"pageInfo":{"hasNextPage":false},"nodes":rows}},
            "source":{"id":"FORK","nameWithOwner":"team/demo","ref":{"target":{"oid":request.head_sha}}}
        }})
    }

    fn creating(request: &GithubCreate) -> Fake {
        Fake::new(
            "case \"$*\" in \
            'repo view --json url') cat view;; \
            *'--input -') cat > submitted; cat result;; \
            *'number=7'*) cat checks;; \
            *) cat prepare;; esac",
        )
        .answer(
            "view",
            &json!({"url":format!("https://{}",gh::full_name(&repo()))}),
        )
        .answer("prepare", &preparing(request, vec![]))
    }

    fn created(request: &GithubCreate) -> Value {
        json!({"number":7,"url":format!("https://{}/pull/7",gh::full_name(&repo())),
            "isDraft":true,"headRepository":{"id":"FORK"},"headRefOid":request.head_sha,
            "headRefName":"feature/work","baseRefName":"main"})
    }

    fn submit(fake: &Fake, folder: &TestRepo, request: &GithubCreate) -> Result<GithubCreated> {
        fake.github.create(
            &folder.registry,
            &folder.path(),
            &folder.ws,
            &repo(),
            request,
        )
    }

    #[test]
    fn create_uses_the_published_fork_and_keeps_user_text_off_the_command_line() {
        let (folder, request) = published();
        let fake = creating(&request).answer(
            "result",
            &json!({"data":{"createPullRequest":{
                "pullRequest":created(&request)
            }}}),
        );
        let result = submit(&fake, &folder, &request).unwrap();
        assert_eq!(result.number, 7);
        assert!(!result.existing);
        let asked = fake.asked();
        assert_eq!(asked.len(), 3);
        assert!(asked[1].contains("ref=refs/heads/feature/work"));
        assert_eq!(asked[2], "api graphql --hostname github.com --input -");
        let input: Value =
            serde_json::from_slice(&std::fs::read(fake.dir.path().join("submitted")).unwrap())
                .unwrap();
        assert_eq!(
            input["variables"]["input"],
            json!({
                "title":request.title,"body":request.body,"draft":true,"maintainerCanModify":false,
                "repositoryId":"BASE","headRepositoryId":"FORK",
                "headRefName":"team:feature/work","baseRefName":"main"
            })
        );
    }

    #[test]
    fn a_created_pull_can_report_a_failed_check_for_the_submitted_commit() {
        let (folder, request) = published();
        let mut commits = page("FAILURE", vec![run("test", "FAILURE", "1", "", "")], None);
        commits["nodes"][0]["commit"]["oid"] = request.head_sha.clone().into();
        let fake = creating(&request)
            .answer(
                "result",
                &json!({"data":{"createPullRequest":{"pullRequest":created(&request)}}}),
            )
            .answer(
                "checks",
                &json!({"data":{"repository":{"pullRequest":{
                    "headRefOid":request.head_sha,"commits":commits
                }}}}),
            );
        let pull = submit(&fake, &folder, &request).unwrap();
        let checks = fake
            .github
            .pull_checks(&repo(), pull.number, &request.head_sha, None)
            .unwrap()
            .unwrap();
        assert_eq!(checks.state, GithubCheckState::Failed);
        assert_eq!(checks.list[0].name, "test");
        assert_eq!(checks.list[0].state, GithubCheckState::Failed);
        assert!(!checks.cut);
    }

    #[test]
    fn a_push_during_creation_reports_the_pull_request_for_review() {
        let (folder, request) = published();
        let mut pull = created(&request);
        pull["headRefOid"] = BASE.into();
        let fake = creating(&request).answer(
            "result",
            &json!({"data":{"createPullRequest":{"pullRequest":pull}}}),
        );
        assert_eq!(
            submit(&fake, &folder, &request).unwrap_err(),
            GithubProblem::failed(
                "Pull request #7 points to a different commit. Review it on GitHub before trying again."
            )
        );
        assert_eq!(
            fake.asked()
                .iter()
                .filter(|s| s.contains("--input"))
                .count(),
            1
        );
    }

    #[test]
    fn a_lost_reply_is_reconciled_without_a_second_write() {
        let (folder, request) = published();
        let fake = creating(&request);
        assert_eq!(
            submit(&fake, &folder, &request).unwrap_err(),
            GithubProblem::failed(
                "The pull request may already be open. Check GitHub before trying again."
            )
        );
        let fake = fake.answer("prepare", &preparing(&request, vec![created(&request)]));
        let result = submit(&fake, &folder, &request).unwrap();
        assert!(result.existing);
        assert_eq!(result.number, 7);
        assert_eq!(
            fake.asked()
                .iter()
                .filter(|s| s.contains("--input"))
                .count(),
            1
        );
    }

    #[test]
    fn an_unknown_destination_or_a_moved_head_stops_before_creation() {
        let (folder, request) = published();
        let mut prepare = preparing(&request, vec![]);
        prepare["data"]["source"]["ref"]["target"]["oid"] = BASE.into();
        let fake = creating(&request).answer("prepare", &prepare);
        let other = GithubRepo {
            name: "other".into(),
            ..repo()
        };
        let unknown = crate::modules::workspace::WorkspaceRegistry::default();
        assert!(fake
            .github
            .create(&unknown, &folder.path(), &folder.ws, &repo(), &request)
            .is_err());
        assert!(fake.asked().is_empty());
        assert!(fake
            .github
            .create(
                &folder.registry,
                &folder.path(),
                &folder.ws,
                &other,
                &request
            )
            .is_err());
        assert_eq!(fake.asked().len(), 1);
        assert_eq!(
            submit(&fake, &folder, &request).unwrap_err(),
            GithubProblem::Moved
        );
        assert_eq!(fake.asked().len(), 2);
        let mut incomplete = preparing(&request, vec![]);
        incomplete["data"]["repository"]["pullRequests"]["pageInfo"]["hasNextPage"] = true.into();
        let fake = fake.answer("prepare", &incomplete);
        assert!(submit(&fake, &folder, &request).is_err());
        assert!(!fake.dir.path().join("submitted").exists());
    }

    #[test]
    fn a_published_branch_cannot_target_itself_in_the_same_repository() {
        let (folder, mut request) = published();
        let url = format!("https://{}", gh::full_name(&repo()));
        folder.git(&["config", "remote.origin.url", &url]);
        request.base = "feature/work".into();
        let mut prepare = preparing(&request, vec![]);
        prepare["data"]["source"]["id"] = "BASE".into();
        prepare["data"]["source"]["nameWithOwner"] =
            prepare["data"]["repository"]["nameWithOwner"].clone();
        let fake = creating(&request).answer("prepare", &prepare);
        assert!(submit(&fake, &folder, &request).is_err());
        assert!(!fake.dir.path().join("submitted").exists());
    }

    #[test]
    fn creation_rejects_ambiguous_remotes_and_unpublished_changes() {
        let (folder, mut request) = published();
        let fake = creating(&request);
        folder.git(&[
            "config",
            "--add",
            "remote.origin.url",
            "https://github.com/other/demo.git",
        ]);
        assert!(submit(&fake, &folder, &request).is_err());
        folder.git(&["config", "--unset-all", "remote.origin.url"]);
        folder.git(&[
            "config",
            "remote.origin.url",
            "git@elsewhere.example:team/demo.git",
        ]);
        assert!(submit(&fake, &folder, &request).is_err());
        folder.git(&[
            "config",
            "remote.origin.url",
            "git@github.com:team/demo.git",
        ]);
        folder.write("change", "local");
        request.head_sha = folder.commit_all("local");
        assert!(submit(&fake, &folder, &request).is_err());
        assert!(fake.asked().is_empty());
    }

    #[test]
    fn what_stands_in_the_way_of_a_merge_is_named() {
        let ask = |mergeable: &str, status: &str, draft: bool| {
            let value = pull(|r| {
                let pr = &mut r["issueOrPullRequest"];
                pr["mergeable"] = mergeable.into();
                pr["mergeStateStatus"] = status.into();
                pr["isDraft"] = draft.into();
            });
            let fake = Fake::new("cat item").answer("item", &value);
            item(&fake).pull.unwrap().mergeable
        };
        assert_eq!(ask("MERGEABLE", "UNSTABLE", false), Mergeable::Yes);
        assert_eq!(ask("MERGEABLE", "BLOCKED", false), Mergeable::Blocked);
        assert_eq!(ask("MERGEABLE", "BEHIND", false), Mergeable::Behind);
        assert_eq!(ask("CONFLICTING", "DIRTY", false), Mergeable::Conflicts);
        assert_eq!(ask("UNKNOWN", "UNKNOWN", false), Mergeable::Checking);
        assert_eq!(ask("UNKNOWN", "CLEAN", false), Mergeable::Checking);
        assert_eq!(ask("MERGEABLE", "CLEAN", true), Mergeable::No);
    }

    #[test]
    fn a_merge_is_pinned_and_never_goes_around_a_rule() {
        let script = "case \"$*\" in api*) cat item;; esac";
        let fake = Fake::new(script).answer("item", &pull(|_| {}));
        fake.github
            .merge(&repo(), 1731, MergeMethod::Squash, HEAD)
            .unwrap();
        assert_eq!(
            fake.asked()[1],
            format!(
                "pr merge 1731 --repo github.com/crynta/terax-ai --squash \
                 --match-head-commit {HEAD}"
            )
        );
    }

    #[test]
    fn a_merge_that_is_not_what_the_person_saw_never_starts() {
        let script = "case \"$*\" in api*) cat item;; esac";
        let refused = |value: Value, method, head: &str| {
            let fake = Fake::new(script).answer("item", &value);
            let problem = fake.github.merge(&repo(), 1731, method, head).unwrap_err();
            assert_eq!(fake.asked().len(), 1, "only the question was sent");
            problem
        };
        let squash = MergeMethod::Squash;
        assert_eq!(refused(pull(|_| {}), squash, BASE), GithubProblem::Moved);
        refused(pull(|_| {}), MergeMethod::Merge, HEAD);
        refused(
            pull(|r| r["viewerPermission"] = "READ".into()),
            squash,
            HEAD,
        );
        let blocked = |r: &mut Value| {
            r["issueOrPullRequest"]["mergeStateStatus"] = "BLOCKED".into();
        };
        refused(pull(blocked), squash, HEAD);
    }

    #[test]
    fn a_diff_too_large_for_one_answer_comes_as_a_list() {
        let script = "case \"$*\" in \
            *compare*) echo 'gh: the diff exceeded the maximum (HTTP 406)' >&2; exit 1;; \
            *files*) cat files;; *) cat item;; esac";
        let files = json!([
            { "filename": "a.rs", "status": "modified", "additions": 1, "deletions": 1,
              "sha": "abc", "patch": "@@ -1 +1 @@\n-one\n+two" },
            { "filename": "big.json", "status": "added", "additions": 9000, "deletions": 0,
              "sha": "def" },
            { "filename": "logo.png", "status": "added", "additions": 0, "deletions": 0,
              "sha": "fed" }
        ]);
        let fake = Fake::new(script)
            .answer("files", &files)
            .answer("item", &pull(|_| {}));
        let found = fake.github.files(&repo(), 1731, BASE, HEAD, None).unwrap();
        assert_eq!(found.patches[0].hunks[0].lines.len(), 2);
        assert!(!found.patches[0].truncated);
        assert!(found.patches[1].truncated);
        assert_eq!(found.files[1].summary.added, 9000);
        assert!(found.files[2].summary.binary);

        // The list is of the newest commit, which is not the one on screen.
        let moved = |r: &mut Value| r["issueOrPullRequest"]["headRefOid"] = BASE.into();
        let fake = fake.answer("item", &pull(moved));
        let problem = fake.github.files(&repo(), 1731, BASE, HEAD, None);
        assert_eq!(problem.unwrap_err(), GithubProblem::Moved);
    }

    #[test]
    fn problems_have_names() {
        let ask = |script: &str| {
            let fake = Fake::new(script);
            fake.github.item(&repo(), 1, None).unwrap_err()
        };
        let signed_out = GithubProblem::SignedOut {
            host: "github.com".into(),
        };
        assert_eq!(ask("exit 4"), signed_out);
        assert_eq!(ask("echo 'gh: Bad (HTTP 401)' >&2; exit 1"), signed_out);
        assert_eq!(
            ask("echo 'gh: Could not resolve to an issue' >&2; exit 1"),
            GithubProblem::NotFound
        );
        assert_eq!(
            ask("echo 'error connecting to api.github.com' >&2; exit 1"),
            GithubProblem::Offline
        );
        assert_eq!(
            ask("echo 'gh: Slow down' >&2; exit 1"),
            GithubProblem::failed("Slow down")
        );
        assert!(matches!(ask("echo nonsense"), GithubProblem::Failed { .. }));

        let missing = Github {
            program: Some("/nowhere/gh".into()),
            ..Github::default()
        };
        assert_eq!(missing.mine(&repo()).unwrap_err(), GithubProblem::NoGh);
    }

    #[test]
    fn a_link_to_an_unknown_host_never_reaches_gh() {
        let fake = Fake::new("cat item").answer("item", &pull(|_| {}));
        for (host, owner) in [("evil.example", "crynta"), ("github.com", "--admin")] {
            let repo = GithubRepo {
                host: host.into(),
                owner: owner.into(),
                ..repo()
            };
            assert_eq!(
                fake.github.item(&repo, 1, None).unwrap_err(),
                GithubProblem::NotFound
            );
        }
        assert!(fake.asked().is_empty());
    }

    #[test]
    fn a_newer_question_stops_the_one_before() {
        let fake = Fake::new("sleep 20");
        let ticket = fake.github.ask("item");
        std::thread::scope(|scope| {
            let first = scope.spawn(|| fake.github.item(&repo(), 1, Some(&ticket)));
            while fake.asked().is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let _newer = fake.github.ask("item");
            assert_eq!(first.join().unwrap().unwrap_err(), GithubProblem::Dropped);
        });
    }

    #[test]
    fn a_list_only_holds_this_repository() {
        let row = |number: u32, name: &str| {
            json!({ "number": number, "title": "t", "state": "OPEN", "isDraft": true,
                "headRefName": "b", "repository": { "nameWithOwner": name },
                "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "PENDING" } } }] } })
        };
        let nodes = [row(1, "Crynta/terax-ai"), row(2, "other/thing")];
        let fake = Fake::new("cat found").answer(
            "found",
            &json!({ "data": { "search": { "nodes": nodes } } }),
        );
        let found = fake
            .github
            .search(&repo(), "a \"b\"\nrepo:other/thing")
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].state, GithubState::Draft);
        assert_eq!(found[0].checks, Some(GithubCheckState::Running));
        let asked = fake.asked();
        assert!(asked[0].contains("-f search=repo:crynta/terax-ai a \"b\" repo:other/thing"));
        assert!(fake.github.search(&repo(), "  ").unwrap().is_empty());
        assert_eq!(fake.asked().len(), asked.len());
    }

    #[test]
    fn a_folder_asks_gh_once_until_its_remotes_change() {
        let folder = TestRepo::new();
        let fake = Fake::new("cat view").answer(
            "view",
            &json!({ "url": "https://git.example.com/team/app" }),
        );
        let ask = || {
            let root = folder.root.to_str().unwrap();
            fake.github
                .repository(&folder.registry, root, &WorkspaceEnv::Local)
        };
        assert_eq!(ask().unwrap_err(), GithubProblem::NotGithub);
        assert!(fake.asked().is_empty(), "no remote, no question");

        folder.git(&["remote", "add", "origin", "git@git.example.com:me/app.git"]);
        let own = ask().unwrap();
        assert_eq!((own.owner.as_str(), own.name.as_str()), ("team", "app"));
        assert_eq!(ask().unwrap(), own);
        assert_eq!(fake.asked().len(), 1);
        assert!(fake.github.admit(&own).is_ok(), "its host is known now");

        folder.git(&["remote", "set-url", "origin", "https://github.com/a/b"]);
        ask().unwrap();
        assert_eq!(fake.asked().len(), 2);
    }

    #[test]
    fn a_folder_with_other_remotes_is_remembered_as_that() {
        let folder = TestRepo::new();
        folder.git(&["remote", "add", "origin", "https://gitlab.com/a/b"]);
        let fake = Fake::new("echo 'none of the git remotes configured' >&2; exit 1");
        for _ in 0..2 {
            let root = folder.root.to_str().unwrap();
            let answer = fake
                .github
                .repository(&folder.registry, root, &WorkspaceEnv::Local);
            assert_eq!(answer.unwrap_err(), GithubProblem::NotGithub);
        }
        assert_eq!(fake.asked().len(), 1);
    }

    #[test]
    fn signing_in_is_only_asked_for_where_github_is_used() {
        let folder = TestRepo::new();
        let fake = Fake::new("exit 4");
        let ask = |url: &str| {
            folder.git(&["config", "remote.origin.url", url]);
            let root = folder.root.to_str().unwrap();
            fake.github
                .repository(&folder.registry, root, &WorkspaceEnv::Local)
                .unwrap_err()
        };
        assert_eq!(ask("https://gitlab.com/a/b"), GithubProblem::NotGithub);
        assert_eq!(
            ask("git@github.com:a/b.git"),
            GithubProblem::SignedOut {
                host: "github.com".into()
            }
        );
    }
}
