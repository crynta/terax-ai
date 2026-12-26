use super::*;

#[test]
fn a_new_query_stops_command_ranking_without_returning_a_partial_list() {
    use terax_state::palette::PaletteCommand;

    let mut commands: Vec<_> = (1..=64)
        .map(|id| PaletteCommand {
            id: format!("tabs.switch.{id}"),
            title: "repo".into(),
            group: "Tabs".into(),
            keywords: Vec::new(),
        })
        .collect();
    commands.push(commands[0].clone());
    let search = |term: &str, cancelled: &(dyn Fn() -> bool + Sync)| {
        run_query(
            PaletteQuery {
                query: term.into(),
                commands: commands.clone(),
                ..Default::default()
            },
            PaletteScope {
                root: None,
                workspace: WorkspaceEnv::Local,
                show_hidden: false,
            },
            &HistorySnapshot::default(),
            &FileIndexState::default(),
            &HistoryState::default(),
            cancelled,
        )
        .unwrap()
    };
    for (term, replacement) in [("", "repo"), ("rep", "")] {
        let state = PaletteState::default();
        let ticket = state.begin("main", 1).unwrap();
        let checks = AtomicU32::new(0);
        let stale = search(term, &|| {
            if checks.fetch_add(1, Ordering::Relaxed) == 7 {
                assert!(state.begin("main", 2).is_some());
            }
            ticket.load(Ordering::Relaxed) != 1
        });
        assert!(stale.is_none());
        assert_eq!(checks.load(Ordering::Relaxed), 8);
        let current = search(replacement, &|| ticket.load(Ordering::Relaxed) != 2);
        assert_eq!(
            current,
            Some(PaletteRows::Commands {
                rows: (1..=64).map(|id| format!("tabs.switch.{id}")).collect()
            })
        );
    }
}

#[test]
fn late_requests_do_not_cancel_newer_work_and_windows_are_independent() {
    let state = PaletteState::default();
    let first = state.begin("main", 1).unwrap();
    let other = state.begin("settings", 1).unwrap();
    let latest = state.begin("main", 3).unwrap();
    assert!(state.begin("main", 2).is_none());
    assert!(state.begin("main", 3).is_none());
    assert_eq!(first.load(Ordering::Relaxed), 3);
    assert_eq!(other.load(Ordering::Relaxed), 1);
    state.close("main");
    assert!(state.begin("main", 1).is_some());
    assert_eq!(latest.load(Ordering::Relaxed), 0);
    assert_eq!(other.load(Ordering::Relaxed), 1);
}

#[test]
fn recent_file_scope_matches_the_legacy_workspace_keys() {
    assert_eq!(workspace_key(&WorkspaceEnv::Local), "local");
    assert_eq!(
        workspace_key(&WorkspaceEnv::Wsl {
            distro: "Ubuntu".into()
        }),
        "wsl:Ubuntu"
    );
}

#[test]
fn file_and_content_queries_read_only_the_requested_search_scope() {
    use terax_state::palette::PaletteBase;
    let included = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let index = FileIndexState::default();
    let shell_history = HistoryState::default();
    let history = HistorySnapshot::default();
    for dir in [&included, &other] {
        std::fs::write(dir.path().join(".hidden.rs"), "line\nneedle").unwrap();
    }
    std::fs::write(included.path().join("main.rs"), "line\nneedle").unwrap();
    let query = |text: &str, dir: &tempfile::TempDir, show_hidden, cancelled| {
        run_query(
            PaletteQuery {
                query: text.into(),
                base: PaletteBase::Files,
                ..Default::default()
            },
            PaletteScope {
                root: Some(dir.path().to_str().unwrap().into()),
                workspace: WorkspaceEnv::Local,
                show_hidden,
            },
            &history,
            &index,
            &shell_history,
            &|| cancelled,
        )
        .unwrap()
    };
    let Some(PaletteRows::Files { target, rows }) = query("rs:2", &included, false, false) else {
        panic!("expected files")
    };
    assert_eq!(target.line, Some(2));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "main.rs");
    assert_eq!(rows[0].indices, [5, 6]);
    let Some(PaletteRows::Files { rows, .. }) = query("rs", &other, false, false) else {
        panic!("expected files")
    };
    assert!(rows.is_empty());
    let Some(PaletteRows::Files { rows, .. }) = query("rs", &other, true, false) else {
        panic!("expected hidden file")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, ".hidden.rs");
    let Some(PaletteRows::Content { rows }) = query("#needle", &included, false, false) else {
        panic!("expected grep hits")
    };
    assert!(rows.iter().any(|row| row.rel == "main.rs" && row.line == 2));
    assert!(rows
        .iter()
        .all(|row| std::path::Path::new(&row.path).starts_with(included.path())));
    assert!(query("rs", &included, true, true).is_none());
}

#[test]
fn files_lookup_handles_native_separator_syntax() {
    use terax_state::palette::PaletteBase;

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/app.ts"), "").unwrap();
    #[cfg(not(windows))]
    std::fs::write(dir.path().join(r"src\app.ts"), "").unwrap();

    let rows = run_query(
        PaletteQuery {
            query: r"src\app.ts:12".into(),
            base: PaletteBase::Files,
            ..Default::default()
        },
        PaletteScope {
            root: Some(dir.path().to_str().unwrap().into()),
            workspace: WorkspaceEnv::Local,
            show_hidden: false,
        },
        &HistorySnapshot::default(),
        &FileIndexState::default(),
        &HistoryState::default(),
        &|| false,
    )
    .unwrap();
    let Some(PaletteRows::Files { target, rows }) = rows else {
        panic!("expected files");
    };
    assert_eq!(target.line, Some(12));
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].rel,
        if cfg!(windows) {
            "src/app.ts"
        } else {
            r"src\app.ts"
        }
    );
}
