use super::*;
use crate::modules::git::testutil::TestRepo;

#[test]
fn history_pages_keep_merge_siblings_and_original_head_after_new_commits() {
    let repo = TestRepo::unborn();
    let dated = |args: &[&str], date: &str| {
        let output = crate::modules::git::testutil::git_command(&repo.root, args)
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    dated(
        &["commit", "--allow-empty", "-m", "initial"],
        "2025-01-05T00:00:00Z",
    );
    repo.git(&["checkout", "-b", "side"]);
    repo.write("side", "side");
    repo.git(&["add", "side"]);
    dated(&["commit", "-m", "side"], "2025-01-03T00:00:00Z");
    let side = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["checkout", "main"]);
    repo.write("main", "main");
    repo.git(&["add", "main"]);
    dated(&["commit", "-m", "main"], "2025-01-04T00:00:00Z");
    repo.git(&["merge", "--no-ff", "--no-edit", "side"]);

    let fetch = |limit, cursor| history_page(&repo.registry, &repo.path(), limit, cursor, &repo.ws);
    let whole = fetch(4, None).unwrap();
    assert!(whole.next_cursor.is_none());
    assert_eq!(whole.commits.len(), 4);
    assert!(whole.commits.iter().any(|commit| commit.sha == side));
    for (index, commit) in whole.commits.iter().enumerate() {
        for parent in &commit.parents {
            assert!(whole.commits[index + 1..].iter().any(|c| &c.sha == parent));
        }
    }

    let first = fetch(1, None).unwrap();
    repo.write("new", "after pagination started");
    repo.commit_all("new head");
    let mut cursor = first.next_cursor;
    let mut commits = first.commits;
    let mut rail_width = first.rail_width;
    let mut rows = first.rows;
    while let Some(next) = cursor {
        let page = fetch(1, Some(next)).unwrap();
        assert_eq!(page.commits.len(), 1);
        assert!(page.rail_width >= rail_width);
        rail_width = page.rail_width;
        commits.extend(page.commits);
        rows.extend(page.rows);
        cursor = page.next_cursor;
    }
    assert_eq!(rows, whole.rows);
    assert_eq!(rail_width, whole.rail_width);
    assert_eq!(
        commits.iter().map(|commit| &commit.sha).collect::<Vec<_>>(),
        whole
            .commits
            .iter()
            .map(|commit| &commit.sha)
            .collect::<Vec<_>>(),
    );
}

#[test]
fn history_page_accepts_an_unborn_repository() {
    let repo = TestRepo::unborn();
    let page = history_page(&repo.registry, &repo.path(), 30, None, &repo.ws).unwrap();
    assert!(page.commits.is_empty());
    assert!(page.rows.is_empty());
    assert!(page.next_cursor.is_none());
}

#[test]
fn history_page_rejects_revision_syntax_in_cursor() {
    let repo = TestRepo::new();
    let cursor = GitHistoryCursor {
        head: "HEAD^".into(),
        offset: 1,
        graph: Default::default(),
    };
    assert!(history_page(&repo.registry, &repo.path(), 30, Some(cursor), &repo.ws).is_err());
}

#[test]
fn history_page_rejects_an_oversized_graph_cursor() {
    let repo = TestRepo::new();
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let graph = serde_json::from_value(serde_json::json!({
        "lanes": vec![head.clone(); 1024],
        "maxLaneCount": 1024,
    }))
    .unwrap();
    let cursor = GitHistoryCursor {
        head,
        offset: 1,
        graph,
    };
    let result = history_page(&repo.registry, &repo.path(), 200, Some(cursor), &repo.ws);
    assert!(matches!(result, Err(error) if error.to_string().contains("oversized graph")));
}

#[test]
fn history_page_cursor_advances_by_actual_rows_when_graph_page_shrinks() {
    let repo = TestRepo::new();
    for i in 0..20 {
        repo.git(&["commit", "--allow-empty", "-m", &format!("commit {i}")]);
    }
    let whole = history_page(&repo.registry, &repo.path(), 200, None, &repo.ws).unwrap();
    let head = whole.commits[0].sha.clone();
    let graph = serde_json::from_value(serde_json::json!({
        "lanes": vec!["f".repeat(head.len()); 500],
        "maxLaneCount": 500,
    }))
    .unwrap();
    let fetch = |cursor| history_page(&repo.registry, &repo.path(), 200, Some(cursor), &repo.ws);
    let first = fetch(GitHistoryCursor {
        head,
        offset: 1,
        graph,
    })
    .unwrap();
    let cursor = first
        .next_cursor
        .expect("a wide graph must reduce the page");
    assert_eq!(cursor.offset as usize, 1 + first.commits.len());
    assert!(!first.commits.is_empty());
    let next = fetch(cursor).unwrap();
    assert_eq!(
        next.commits[0].sha,
        whole.commits[1 + first.commits.len()].sha
    );
}

#[test]
fn commit_files_lists_the_root_commit_and_a_merge_against_its_first_parent() {
    let repo = TestRepo::new();
    let files = |sha: &str| commit_files(&repo.registry, &repo.path(), sha, &repo.ws).unwrap();

    // The root commit has no parent; its file list is the whole tree.
    let root = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let root_files = files(&root);
    assert_eq!(root_files.len(), 1);
    assert_eq!(root_files[0].path, "README.md");
    assert_eq!(root_files[0].status, "A");
    assert_eq!(root_files[0].status_label, "Added");

    repo.git(&["checkout", "-b", "side"]);
    repo.write("side.txt", "side\n");
    repo.commit_all("side");
    repo.git(&["checkout", "main"]);
    repo.write("main.txt", "main\n");
    repo.commit_all("main");
    repo.git(&["merge", "--no-ff", "--no-edit", "side"]);

    // A merge has no diff of its own; the file list is what it brought in
    // relative to its first parent, the same diff `commit_file_diff` shows.
    let merge = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let paths: Vec<String> = files(&merge).into_iter().map(|file| file.path).collect();
    assert_eq!(paths, ["side.txt"]);
}
