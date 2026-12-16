use super::*;

fn input() -> ContextInput {
    ContextInput {
        enabled: true,
        sidebar_view: SidebarView::Explorer,
        active_tab: ActiveTab::Terminal {
            cwd: Some("/repos/active".into()),
        },
        explorer_root: Some("/repos/explorer".into()),
        workspace_fallback_path: Some("/fallback".into()),
        ..ContextInput::default()
    }
}

#[test]
fn active_context_prefers_focused_terminal_leaf() {
    let plan = plan_context(input(), None);
    assert_eq!(plan.active_context_path.as_deref(), Some("/repos/active"));
}

#[test]
fn active_context_uses_editor_parent_on_windows() {
    let plan = plan_context(
        ContextInput {
            active_tab: ActiveTab::Editor {
                path: r"C:\repo\src\main.ts".into(),
            },
            ..input()
        },
        None,
    );
    assert_eq!(plan.active_context_path.as_deref(), Some("C:/repo/src"));
}

#[test]
fn active_context_preserves_filesystem_roots() {
    for (path, root) in [("/main.ts", "/"), (r"C:\main.ts", "C:/")] {
        let plan = plan_context(
            ContextInput {
                active_tab: ActiveTab::Editor { path: path.into() },
                ..input()
            },
            None,
        );
        assert_eq!(plan.active_context_path.as_deref(), Some(root));
    }
}

#[test]
fn active_context_uses_the_git_tabs_repository() {
    let plan = plan_context(
        ContextInput {
            active_tab: ActiveTab::GitHistory {
                repo_root: "/repos/history".into(),
            },
            ..input()
        },
        None,
    );
    assert_eq!(plan.active_context_path.as_deref(), Some("/repos/history"));
}

#[test]
fn fixed_summary_target_applies_in_source_control() {
    let plan = plan_context(
        ContextInput {
            sidebar_view: SidebarView::SourceControl,
            ..input()
        },
        Some("/repos/fixed"),
    );
    assert_eq!(plan.summary_path.as_deref(), Some("/repos/fixed"));
}

#[test]
fn fixed_target_does_not_leak_into_explorer_or_badge() {
    let plan = plan_context(input(), Some("/repos/fixed"));
    assert_eq!(plan.summary_path.as_deref(), Some("/repos/explorer"));
}

#[test]
fn git_tab_summary_keeps_active_repo_outside_source_control() {
    let plan = plan_context(
        ContextInput {
            active_tab: ActiveTab::GitHistory {
                repo_root: "/repos/history".into(),
            },
            has_open_git_tab: true,
            ..input()
        },
        Some("/repos/fixed"),
    );
    assert_eq!(plan.summary_path.as_deref(), Some("/repos/history"));
}

#[test]
fn graph_routes_to_fixed_target_only_from_source_control() {
    for (sidebar_view, root) in [
        (SidebarView::SourceControl, "/repos/fixed"),
        (SidebarView::Explorer, "/repos/active"),
    ] {
        let plan = plan_context(
            ContextInput {
                sidebar_view,
                ..input()
            },
            Some("/repos/fixed"),
        );
        assert_eq!(plan.graph_path.as_deref(), Some(root));
    }
}

#[test]
fn pin_masks_a_previous_repository() {
    let loaded = LoadedContext {
        context_path: Some("/repos/previous".into()),
        repo_root: Some("/repos/previous".into()),
        ..LoadedContext::default()
    };
    assert!(loaded.pin_pending(Some("/repos/fixed")));
}

#[test]
fn pin_masks_loading_until_selected_repository_is_loaded() {
    let loaded = LoadedContext {
        context_path: Some("/repos/fixed".into()),
        is_loading: true,
        ..LoadedContext::default()
    };
    assert!(loaded.pin_pending(Some("/repos/fixed")));
}

#[test]
fn pin_reveals_completed_error_or_no_repository() {
    let loaded = LoadedContext {
        context_path: Some("/repos/fixed".into()),
        ..LoadedContext::default()
    };
    assert!(!loaded.pin_pending(Some("/repos/fixed")));
}

#[test]
fn no_live_consumer_for_terminal_editor_or_no_tab() {
    for active_tab in [
        ActiveTab::Terminal { cwd: None },
        ActiveTab::Editor {
            path: "/repo/file".into(),
        },
        ActiveTab::Other,
    ] {
        let input = ContextInput {
            active_tab,
            ..input()
        };
        assert!(!StatusConsumers::from_input(&input).is_live());
    }
}

#[test]
fn source_control_consumes_only_with_sidebar_expanded() {
    for sidebar_collapsed in [true, false] {
        let input = ContextInput {
            sidebar_collapsed,
            sidebar_view: SidebarView::SourceControl,
            ..input()
        };
        assert_eq!(
            StatusConsumers::from_input(&input).is_live(),
            !sidebar_collapsed
        );
    }
}

#[test]
fn git_tabs_consume_even_when_sidebar_is_collapsed() {
    for active_tab in [
        ActiveTab::GitDiff {
            repo_root: "/repo".into(),
        },
        ActiveTab::GitHistory {
            repo_root: "/repo".into(),
        },
        ActiveTab::GitCommitFile {
            repo_root: "/repo".into(),
        },
    ] {
        let input = ContextInput {
            active_tab,
            sidebar_collapsed: true,
            ..input()
        };
        assert!(StatusConsumers::from_input(&input).is_live());
    }
    for active_tab in [ActiveTab::Terminal { cwd: None }, ActiveTab::Other] {
        assert!(active_tab.git_root().is_none());
    }
}

#[test]
fn explorer_decoration_consumer_requires_visible_explorer() {
    for (sidebar_view, sidebar_collapsed, decorations) in [
        (SidebarView::Explorer, false, true),
        (SidebarView::Explorer, true, false),
        (SidebarView::SourceControl, false, false),
    ] {
        let input = ContextInput {
            explorer_git_decorations: true,
            sidebar_view,
            sidebar_collapsed,
            ..input()
        };
        assert_eq!(
            StatusConsumers::from_input(&input).explorer_decorations,
            decorations
        );
    }
}

#[test]
fn rail_badge_is_not_a_live_consumer() {
    assert_eq!(
        StatusConsumers::from_input(&input()),
        StatusConsumers {
            panel: false,
            git_tab: false,
            explorer_decorations: false
        }
    );
}

#[test]
fn exact_context_retains_canonical_repo_resolved_from_symlink() {
    assert_eq!(
        repository_for_context(
            Some("/real/repo"),
            Some("/work/link/src"),
            Some("/work/link/src")
        ),
        Some("/real/repo")
    );
}

#[test]
fn context_retains_repository_across_subdirectories() {
    assert_eq!(
        repository_for_context(Some("/repo"), Some("/repo/a"), Some("/repo/b")),
        Some("/repo")
    );
}

#[test]
fn context_drops_stale_or_missing_repository() {
    assert_eq!(
        repository_for_context(Some("/real/repo"), Some("/work/link/src"), Some("/other")),
        None
    );
    assert_eq!(
        repository_for_context(Some("/repo"), Some("/repo/a"), None),
        None
    );
    assert_eq!(
        repository_for_context(None, Some("/other"), Some("/other")),
        None
    );
}

#[test]
fn repository_contains_root_and_descendants() {
    for context in ["/repo", "/repo/packages/app"] {
        assert!(repository_contains_context(Some("/repo"), Some(context)));
    }
}

#[test]
fn repository_rejects_prefix_siblings_and_case_mismatches_on_posix() {
    assert!(!repository_contains_context(
        Some("/repo"),
        Some("/repo-other/app")
    ));
    assert!(!repository_contains_context(
        Some("/Repo"),
        Some("/repo/app")
    ));
}

#[test]
fn repository_normalizes_windows_drive_letter_and_separators() {
    assert!(repository_contains_context(
        Some(r"C:\Repo"),
        Some("c:/repo/packages/app")
    ));
}

#[test]
fn repository_normalizes_unc_server_and_share_casing() {
    assert!(repository_contains_context(
        Some(r"\\SERVER\Share\Repo"),
        Some("//server/share/repo/packages/app")
    ));
}

#[test]
fn repository_contains_paths_at_filesystem_roots() {
    assert!(repository_contains_context(Some("/"), Some("/workspace")));
    assert!(repository_contains_context(
        Some("C:/"),
        Some("C:/workspace")
    ));
}

fn loaded() -> LoadedContext {
    LoadedContext {
        context_path: Some("/repo".into()),
        repo_root: Some("/repo".into()),
        has_repo: true,
        has_status: true,
        is_loading: false,
        local_error: Some("old error".into()),
        last_remote_error: Some("old remote error".into()),
    }
}

#[test]
fn beginning_load_clears_stale_repository() {
    let state = loaded().begin_refresh("/new/repo".into(), false);
    assert_eq!(
        state,
        LoadedContext {
            context_path: Some("/new/repo".into()),
            is_loading: true,
            ..LoadedContext::default()
        }
    );
}

#[test]
fn beginning_load_preserves_data_for_same_repository() {
    let state = loaded().begin_refresh("/repo/packages/app".into(), true);
    assert_eq!(
        state,
        LoadedContext {
            context_path: Some("/repo/packages/app".into()),
            is_loading: true,
            local_error: None,
            ..loaded()
        }
    );
}

#[test]
fn disabled_context_resets() {
    assert_eq!(
        plan_context_refresh(false, true, Some("/repo/app"), &loaded(), 60_000),
        ContextRefresh::Reset
    );
}

#[test]
fn live_consumer_refreshes_stale_or_missing_repo() {
    for state in [loaded(), LoadedContext::default()] {
        assert_eq!(
            plan_context_refresh(true, true, Some("/repo/app"), &state, 60_000),
            ContextRefresh::Refresh
        );
    }
}

#[test]
fn very_fresh_status_is_reused_when_context_stays_in_repo() {
    assert_eq!(
        plan_context_refresh(true, true, Some("/repo/app"), &loaded(), 500),
        ContextRefresh::Reuse
    );
    assert_eq!(
        plan_context_refresh(true, true, Some("/other"), &loaded(), 500),
        ContextRefresh::Refresh
    );
}

#[test]
fn in_flight_context_change_refreshes_fresh_status() {
    let loaded = LoadedContext {
        is_loading: true,
        ..loaded()
    };
    assert_eq!(
        plan_context_refresh(true, true, Some("/repo/app"), &loaded, 500),
        ContextRefresh::Refresh
    );
}

#[test]
fn hidden_consumers_never_refresh() {
    for age in [0, 500, 60_000, 3_600_000] {
        for path in [Some("/repo/app"), Some("/other"), None] {
            assert_ne!(
                plan_context_refresh(true, false, path, &loaded(), age),
                ContextRefresh::Refresh
            );
        }
    }
}

#[test]
fn hidden_consumers_keep_snapshot_inside_repo() {
    assert_eq!(
        plan_context_refresh(true, false, Some("/repo/app"), &loaded(), 60_000),
        ContextRefresh::Keep
    );
}

#[test]
fn hidden_consumers_clear_snapshot_outside_repo() {
    for path in [Some("/other"), None] {
        assert_eq!(
            plan_context_refresh(true, false, path, &loaded(), 60_000),
            ContextRefresh::Clear
        );
    }
}

#[test]
fn hidden_consumers_keep_empty_snapshot() {
    assert_eq!(
        plan_context_refresh(
            true,
            false,
            Some("/repo/app"),
            &LoadedContext::default(),
            60_000
        ),
        ContextRefresh::Keep
    );
}

#[test]
fn showing_consumer_refreshes_stale_status() {
    let input = ContextInput {
        sidebar_view: SidebarView::SourceControl,
        sidebar_collapsed: true,
        active_tab: ActiveTab::Terminal {
            cwd: Some("/repo/app".into()),
        },
        age_ms: Some(60_000),
        loaded: loaded(),
        ..input()
    };
    let hidden = plan_context(input.clone(), None);
    let shown = plan_context(
        ContextInput {
            sidebar_collapsed: false,
            ..input
        },
        None,
    );
    assert_eq!(
        [hidden.refresh, shown.refresh],
        [ContextRefresh::Keep, ContextRefresh::Refresh]
    );
    assert!(hidden.begin_refresh.is_none());
    assert!(shown.begin_refresh.unwrap().has_status);
}

#[test]
fn current_symlink_context_reuses_fresh_status() {
    let loaded = LoadedContext {
        repo_root: Some("/real/repo".into()),
        context_path: Some("/work/link/src".into()),
        ..loaded()
    };
    assert_eq!(
        plan_context_refresh(true, true, Some("/work/link/src"), &loaded, 500),
        ContextRefresh::Reuse,
    );
    assert_eq!(
        plan_context_refresh(true, true, Some("/work/another"), &loaded, 500),
        ContextRefresh::Refresh,
    );
}
