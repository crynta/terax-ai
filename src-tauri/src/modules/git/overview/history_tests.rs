use std::fs;

use super::history::{
    self, WorktreeAncestry as Ancestry, WorktreeComparison, WorktreeDefault, WorktreeDivergence,
    WorktreeEvidence as Evidence,
};
use super::request::Request;
use crate::modules::git::testutil::{git_in, scratch, TestRepo};
use crate::modules::git::utils::{authorized_repo_root, ResolvedGitDirectory};

const MAIN: &str = "refs/heads/main";

fn inspect(repo: &TestRepo) -> (Request, ResolvedGitDirectory) {
    let directory = authorized_repo_root(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let request = Request::start(&repo.path(), "history".into()).unwrap();
    (request, directory)
}

fn against_main(repo: &TestRepo, head: &str) -> WorktreeComparison {
    let (request, root) = inspect(repo);
    let default = history::branches(&request.job, &root, Some(MAIN))
        .unwrap()
        .default;
    history::compare(&request.job, &root, Some(head), &default, false)
}

fn check(
    result: WorktreeComparison,
    ancestry: Ancestry,
    reason: Evidence,
    counts: Option<(u32, u32)>,
) {
    assert_eq!(
        result,
        WorktreeComparison {
            ancestry,
            reason,
            divergence: counts.map(|(ahead, behind)| WorktreeDivergence { ahead, behind }),
        }
    );
}

#[test]
fn reverting_a_merge_removes_the_content_but_not_its_ancestry() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-qb", "topic"]);
    repo.write("feature", "one\n");
    let tip = repo.commit_all("feature");
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "--no-ff", "-m", "integrate", "topic"]);
    check(
        against_main(&repo, &tip),
        Ancestry::Reachable,
        Evidence::Ancestor,
        Some((0, 1)),
    );

    repo.git(&["revert", "--no-edit", "-m", "1", "HEAD"]);
    assert!(!repo.exists("feature"));
    check(
        against_main(&repo, &tip),
        Ancestry::Reachable,
        Evidence::Ancestor,
        Some((0, 2)),
    );
}

#[test]
fn a_branch_can_be_two_commits_ahead_with_no_net_change() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-qb", "topic"]);
    repo.write("feature", "one\n");
    repo.commit_all("feature");
    repo.git(&["revert", "--no-edit", "HEAD"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    assert!(repo
        .git(&["diff", "--name-only", "main", "HEAD", "--"])
        .is_empty());
    check(
        against_main(&repo, head.trim()),
        Ancestry::NotReachable,
        Evidence::EmptyChange,
        Some((2, 0)),
    );
}

#[test]
fn partial_pick_revert_and_squash_are_compared_by_their_current_tree_changes() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-qb", "topic"]);
    repo.write("first file", "one\n");
    let first = repo.commit_all("first");
    repo.write("second", "two\n");
    let tip = repo.commit_all("second");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("unrelated", "new base\n");
    repo.commit_all("base");
    let expect = |reason, behind| {
        check(
            against_main(&repo, &tip),
            Ancestry::NotReachable,
            reason,
            Some((2, behind)),
        );
    };

    repo.git(&["cherry-pick", &first]);
    expect(Evidence::PartialMatch, 2);
    repo.git(&["revert", "--no-edit", "HEAD"]);
    expect(Evidence::BranchOnlyChanges, 3);
    repo.git(&["merge", "--squash", "topic"]);
    repo.git(&["commit", "-qm", "squash"]);
    expect(Evidence::MatchingChanges, 4);
    repo.write("first file", "changed\n");
    repo.write("second", "different\n");
    repo.commit_all("edit both files");
    expect(Evidence::OverlappingChanges, 5);
}

#[test]
fn rebasing_changes_the_reachable_commit_even_when_the_patch_matches() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-qb", "topic"]);
    repo.write("feature", "one\n");
    let original = repo.commit_all("feature");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("unrelated", "two\n");
    repo.commit_all("base");
    repo.git(&["rebase", "main", "topic"]);
    let rebased = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "--ff-only", "topic"]);

    check(
        against_main(&repo, &original),
        Ancestry::NotReachable,
        Evidence::MatchingChanges,
        Some((1, 2)),
    );
    check(
        against_main(&repo, rebased.trim()),
        Ancestry::Reachable,
        Evidence::SameCommit,
        Some((0, 0)),
    );
}

#[test]
fn two_remote_defaults_on_the_same_commit_still_need_a_choice() {
    let repo = TestRepo::new();
    let (request, root) = inspect(&repo);
    let default = |selected| {
        history::branches(&request.job, &root, selected)
            .unwrap()
            .default
    };
    let head = repo.git(&["rev-parse", "HEAD"]);
    let track = |name| {
        let target = format!("refs/remotes/{name}/trunk");
        repo.git(&["update-ref", &target, "HEAD"]);
        repo.git(&[
            "symbolic-ref",
            &format!("refs/remotes/{name}/HEAD"),
            &target,
        ]);
    };
    assert!(
        matches!(default(None), WorktreeDefault::Unknown { choices, .. } if choices.is_empty())
    );
    track("upstream");
    let upstream = WorktreeDefault::Known {
        reference: "refs/remotes/upstream/trunk".into(),
        commit: head.trim().into(),
    };
    assert_eq!(default(None), upstream);
    track("origin");
    let WorktreeDefault::Unknown { choices, .. } = default(None) else {
        panic!("two remote defaults need an explicit selection");
    };
    assert_eq!(
        choices,
        ["refs/remotes/origin/trunk", "refs/remotes/upstream/trunk"]
    );
    assert_eq!(default(Some("refs/remotes/upstream/trunk")), upstream);
}

#[test]
fn a_chosen_base_is_resolved_again_after_moving_or_deleting_the_ref() {
    let repo = TestRepo::new();
    repo.git(&["branch", "base"]);
    repo.write("feature", "change\n");
    let tip = repo.commit_all("advance");
    let (request, root) = inspect(&repo);
    let compare = |head| {
        let base = history::branches(&request.job, &root, Some("refs/heads/base"))
            .unwrap()
            .default;
        history::compare(&request.job, &root, head, &base, false)
    };
    check(compare(None), Ancestry::Unknown, Evidence::NoCommit, None);
    check(
        compare(Some(&tip)),
        Ancestry::NotReachable,
        Evidence::BranchOnlyChanges,
        Some((1, 0)),
    );
    repo.git(&["update-ref", "refs/heads/base", &tip]);
    check(
        compare(Some(&tip)),
        Ancestry::Reachable,
        Evidence::SameCommit,
        Some((0, 0)),
    );
    repo.git(&["update-ref", "-d", "refs/heads/base"]);
    check(
        compare(Some(&tip)),
        Ancestry::Unknown,
        Evidence::NoDefault,
        None,
    );
}

#[test]
fn shallow_clones_prove_identical_tips_but_not_missing_ancestry() {
    let source = TestRepo::new();
    let earlier = source.git(&["rev-parse", "HEAD"]);
    source.git(&["branch", "topic"]);
    source.write("later", "next\n");
    let tip = source.commit_all("advance");
    let (_keep, root) = scratch();
    let path = root.to_str().unwrap();
    source.git(&[
        "clone",
        "-q",
        "--no-local",
        "--depth=1",
        "--no-single-branch",
        ".",
        path,
    ]);
    assert_eq!(
        git_in(&root, &["rev-parse", "--is-shallow-repository"]).trim(),
        "true"
    );
    assert_eq!(
        git_in(&root, &["rev-parse", "refs/remotes/origin/topic"]),
        earlier
    );
    source.registry.authorize(&root).unwrap();
    let request = Request::start(path, "shallow".into()).unwrap();
    let catalog = super::Catalog::read(&request.job, &source.registry, path, &source.ws).unwrap();
    assert!(catalog.shallow);
    let default = history::branches(&request.job, &catalog.repo, Some(MAIN))
        .unwrap()
        .default;
    let compare = |head| {
        history::compare(
            &request.job,
            &catalog.repo,
            Some(head),
            &default,
            catalog.shallow,
        )
    };
    check(
        compare(earlier.trim()),
        Ancestry::Unknown,
        Evidence::ShallowHistory,
        None,
    );
    check(
        compare(&tip),
        Ancestry::Reachable,
        Evidence::SameCommit,
        Some((0, 0)),
    );
}

#[test]
fn a_missing_commit_stays_missing_even_with_a_local_promisor() {
    let repo = TestRepo::new();
    let source = TestRepo::new();
    source.write("remote-only", "remote\n");
    let missing = source.commit_all("unfetched");
    repo.git(&["remote", "add", "origin", &source.path()]);
    repo.git(&["config", "core.repositoryformatversion", "1"]);
    repo.git(&["config", "extensions.partialclone", "origin"]);
    repo.git(&["config", "remote.origin.promisor", "true"]);

    let snapshot = || {
        ["index", "config", "HEAD"].map(|file| {
            let path = repo.root.join(".git").join(file);
            (
                fs::read(&path).unwrap(),
                fs::metadata(path).unwrap().modified().unwrap(),
            )
        })
    };
    let before = snapshot();
    check(
        against_main(&repo, &missing),
        Ancestry::Unknown,
        Evidence::IncompleteHistory,
        None,
    );
    assert_eq!(snapshot(), before);
    assert!(!repo.exists(".git/index.lock"));
    assert!(!repo.exists(".git/FETCH_HEAD"));
    assert!(!repo.exists(&format!(".git/objects/{}/{}", &missing[..2], &missing[2..])));
    assert_eq!(
        fs::read_dir(repo.root.join(".git/objects/pack"))
            .unwrap()
            .count(),
        0
    );
}
