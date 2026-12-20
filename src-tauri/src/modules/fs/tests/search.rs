use super::*;

fn packed(paths: &[&str]) -> Packed {
    let mut out = Packed::default();
    for path in paths {
        assert!(out.push(path, false));
    }
    out
}

fn ranked(paths: &[&str], query: &str, cap: usize) -> Vec<String> {
    let entries = packed(paths);
    rank_fuzzy(&entries, query, cap, false, &|| false)
        .unwrap()
        .into_iter()
        .map(|(_, i)| entries.get(i).0.to_string())
        .collect()
}

#[test]
fn rank_fuzzy_prefers_name_and_shorter_path() {
    let out = ranked(
        &["src/deeply/nested/config.rs", "config.rs", "src/main.rs"],
        "config",
        10,
    );
    assert_eq!(out[0], "config.rs");
    assert!(!out.iter().any(|h| h == "src/main.rs"));
}

#[test]
fn rank_fuzzy_matches_subsequence() {
    let out = ranked(&["CommandPalette.tsx", "readme.md"], "cmdp", 10);
    assert_eq!(out, vec!["CommandPalette.tsx".to_string()]);
}

#[test]
fn rank_fuzzy_stops_when_superseded() {
    let entries = packed(&["a.rs", "b.rs"]);
    assert!(rank_fuzzy(&entries, "rs", 10, false, &|| true).is_none());
}

#[test]
fn a_superseded_search_returns_a_cancelled_marker_without_walking() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "").unwrap();
    let state = FileIndexState::default();
    let out = run_search(
        &state,
        dir.path().to_string_lossy().into_owned(),
        "a".into(),
        None,
        None,
        None,
        SearchOptions::default(),
        &|| true,
    )
    .unwrap();
    assert!(out.cancelled);
    assert!(out.hits.is_empty());
}

#[test]
fn repeated_queries_reuse_one_walk_and_see_new_files_after_a_change_event() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha.rs"), "").unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    let state = FileIndexState::default();
    let search = |q: &str| {
        run_search(
            &state,
            root.clone(),
            q.into(),
            None,
            None,
            None,
            SearchOptions::default(),
            &|| false,
        )
        .unwrap()
        .hits
        .len()
    };
    assert_eq!(search("alpha"), 1);

    std::fs::write(dir.path().join("alphabet.rs"), "").unwrap();
    assert_eq!(
        search("alpha"),
        1,
        "cached list does not see the new file yet"
    );

    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    state.note_change(&crate::modules::fs::to_canon(canonical));
    assert_eq!(search("alpha"), 2);
}

#[test]
fn rank_fuzzy_can_leave_directories_out() {
    let mut entries = Packed::default();
    assert!(entries.push("src", true));
    assert!(entries.push("src/lib.rs", false));
    let all = rank_fuzzy(&entries, "src", 10, false, &|| false).unwrap();
    let files = rank_fuzzy(&entries, "src", 10, true, &|| false).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(files.len(), 1);
    assert_eq!(entries.get(files[0].1).0, "src/lib.rs");
}

#[test]
fn hits_carry_scores_and_sorted_match_indices_only_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.rs"), "").unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    let state = FileIndexState::default();
    let search = |with_indices| {
        run_search(
            &state,
            root.clone(),
            "cfg".into(),
            None,
            None,
            None,
            SearchOptions {
                files_only: true,
                with_indices,
            },
            &|| false,
        )
        .unwrap()
        .hits
    };
    let plain = search(false);
    assert_eq!(plain.len(), 1);
    assert!(plain[0].score > 0);
    assert!(plain[0].indices.is_empty());

    let marked = search(true);
    assert_eq!(marked[0].indices, vec![0, 3, 5]);
}

#[test]
fn path_rank_matches_graphemes_and_highlights_all_their_scalars() {
    for (path, query, indices) in [
        ("a\u{301}b.rs", "ab", &[0, 1, 2][..]),
        ("👩\u{200d}💻-b.rs", "👩b", &[0, 1, 2, 4][..]),
        ("👩\u{200d}💻-b.rs", "b", &[4][..]),
    ] {
        let mut entries = Packed::default();
        assert!(entries.push(path, false));
        assert_eq!(
            rank_fuzzy(&entries, query, 1, true, &|| false)
                .unwrap()
                .len(),
            1,
            "{path} should match {query}",
        );
        assert_eq!(IndexFinder::new(query).indices(path), indices);
    }
}

#[test]
fn warming_builds_the_index_once_so_the_first_search_reuses_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha.rs"), "").unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    let state = FileIndexState::default();
    run_warm_index(&state, root.clone(), None, None, &|| false).unwrap();

    // A file added after the warm-up is invisible: the search reused the cache.
    std::fs::write(dir.path().join("alphabet.rs"), "").unwrap();
    let hits = run_search(
        &state,
        root,
        "alpha".into(),
        None,
        None,
        None,
        SearchOptions::default(),
        &|| false,
    )
    .unwrap()
    .hits;
    assert_eq!(hits.len(), 1);
}

#[test]
fn warming_rejects_roots_that_are_not_directories() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    std::fs::write(&file, "").unwrap();
    let state = FileIndexState::default();
    let err = run_warm_index(
        &state,
        file.to_string_lossy().into_owned(),
        None,
        None,
        &|| false,
    );
    assert!(err.unwrap_err().starts_with("not a directory"));
    assert!(run_warm_index(&state, "/definitely/not/here".into(), None, None, &|| false).is_err());
}
