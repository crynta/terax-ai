use super::*;
use std::collections::BTreeMap;

type Files = BTreeMap<PathBuf, Option<(SystemTime, Vec<u8>)>>;

fn snapshot(root: &Path) -> Files {
    let mut files = Files::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let meta = entry.metadata().unwrap();
            let contents = if meta.is_dir() {
                pending.push(path.clone());
                None
            } else {
                assert!(meta.is_file());
                Some((meta.modified().unwrap(), fs::read(&path).unwrap()))
            };
            files.insert(path, contents);
        }
    }
    files
}

fn read_linked(base: &Path, linked: &str, admin: &str) -> WorktreeChanges {
    let registry = WorkspaceRegistry::default();
    registry.authorize(linked).unwrap();
    let request = inspect(base);
    let job = &request.job;
    let before = snapshot(base);
    let batch = Batch::prepare(
        job,
        &registry,
        linked,
        &WorkspaceEnv::Local,
        Some("refs/heads/main".into()),
    )
    .unwrap();
    assert_eq!(batch.catalog.rows[0].access, WorktreeAccess::UnknownMain);
    assert_eq!(
        batch.catalog.common_dir().unwrap(),
        fs::canonicalize(admin).unwrap()
    );
    let row = batch
        .detail(job, &registry, linked.to_owned(), &OnceLock::new())
        .unwrap();
    batch
        .verify(job, &registry, std::slice::from_ref(&row))
        .unwrap();
    assert!(snapshot(base) == before, "inspection changed the fixture");
    assert!(!authorized(&registry, Path::new(admin)));

    let detail = row.detail;
    assert_eq!(detail.path, linked);
    assert!(detail.unavailable.is_none());
    assert!(detail.operations.unwrap().is_empty());
    assert_eq!(
        detail.comparison.reason,
        history::WorktreeEvidence::SameCommit
    );
    detail.status_snapshot.unwrap().changes
}

#[test]
fn clean_status_and_matching_heads_can_hide_a_checkout_private_commit() {
    let (_dir, base) = scratch();
    let (main, linked, admin) = separate_checkout(&base);
    let root = Path::new(&linked);
    let private = "refs/worktree/private";
    let oid = git_in(
        root,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "private"],
    );
    git_in(root, &["update-ref", private, oid.trim()]);
    let refs = [
        "for-each-ref",
        "--format=%(refname)",
        "--contains",
        oid.trim(),
    ];
    assert_eq!(git_in(root, &refs).trim(), private);
    assert!(git_in(Path::new(&main), &refs).is_empty());

    let changes = read_linked(&base, &linked, &admin);
    assert_eq!(
        (
            changes.staged,
            changes.unstaged,
            changes.untracked,
            changes.conflicted
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(git_in(root, &["rev-parse", private]), oid);
}

#[test]
fn a_late_write_preserves_index_content_distinct_from_head_and_disk() {
    let (_dir, base) = scratch();
    let (_, linked, admin) = separate_checkout(&base);
    let root = Path::new(&linked);
    let file = root.join("file");
    fs::write(&file, b"staged only").unwrap();
    git_in(root, &["add", "--", "file"]);
    let old = read_linked(&base, &linked, &admin);
    let index = git_in(root, &["ls-files", "--stage", "--", "file"]);

    fs::write(&file, b"different later contents").unwrap();
    let fresh = read_linked(&base, &linked, &admin);
    assert_eq!((old.staged, old.unstaged), (1, 0));
    assert_eq!((fresh.staged, fresh.unstaged), (1, 1));
    assert_eq!(git_in(root, &["ls-files", "--stage", "--", "file"]), index);
    assert_eq!(git_in(root, &["cat-file", "blob", "HEAD:file"]), "abc");
    assert_eq!(git_in(root, &["cat-file", "blob", ":file"]), "staged only");
    assert_eq!(fs::read(file).unwrap(), b"different later contents");
}
