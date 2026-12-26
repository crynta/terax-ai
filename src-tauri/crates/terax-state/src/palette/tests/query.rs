use super::ranking::{
    boost_recent, parse_file_target, recent_to_hits, relative_to, PaletteMatcher,
};
use super::*;

#[test]
fn routes_prefixes_and_trims_terms_by_base() {
    use PaletteBase::{Commands, Files};
    let cases = [
        (
            Commands,
            "  foo ",
            PalettePlan::Commands { term: "foo".into() },
        ),
        (
            Commands,
            ">git",
            PalettePlan::History { term: "git".into() },
        ),
        (
            Commands,
            "# useState",
            PalettePlan::Content {
                term: "useState".into(),
                lookup: true,
            },
        ),
        (Commands, "?", PalettePlan::Help),
        (
            Commands,
            "/ app.tsx",
            PalettePlan::Files {
                target: parse_file_target("app.tsx"),
                lookup: true,
            },
        ),
        (
            Files,
            " App.tsx:12 ",
            PalettePlan::Files {
                target: parse_file_target("App.tsx:12"),
                lookup: true,
            },
        ),
        (Files, ">git", PalettePlan::History { term: "git".into() }),
        (
            Files,
            "#todo",
            PalettePlan::Content {
                term: "todo".into(),
                lookup: true,
            },
        ),
        (
            Files,
            "/src",
            PalettePlan::Files {
                target: parse_file_target("/src"),
                lookup: true,
            },
        ),
    ];
    for (base, raw, expected) in cases {
        let query = PaletteQuery {
            query: raw.into(),
            base,
            ..Default::default()
        };
        assert_eq!(query.plan(true), expected, "{raw}");
    }

    assert!(mode_hints(Commands).iter().any(|hint| hint.sigil == "/"));
    assert!(!mode_hints(Files).iter().any(|hint| hint.sigil == "/"));
}

#[test]
fn routes_themes_without_interpreting_prefixes() {
    let query = PaletteQuery {
        query: " #Dark ".into(),
        page: PalettePage::Themes,
        ..Default::default()
    };
    assert_eq!(
        query.plan(true),
        PalettePlan::Themes {
            term: "#dark".into()
        }
    );
}

#[test]
fn looks_up_only_eligible_queries() {
    for (raw, has_root, expected) in [
        ("#a", true, false),
        ("#ab", true, true),
        ("#😀", true, true),
        ("#ab", false, false),
        ("/file", false, false),
        ("/:12", true, false),
        ("/file", true, true),
    ] {
        let query = PaletteQuery {
            query: raw.into(),
            ..Default::default()
        };
        let lookup = match query.plan(has_root) {
            PalettePlan::Content { lookup, .. } | PalettePlan::Files { lookup, .. } => lookup,
            plan => panic!("unexpected lookup plan: {plan:?}"),
        };
        assert_eq!(lookup, expected, "{raw}");
    }
}

#[test]
fn fuzzy_candidates_keep_existing_match_and_score_behavior() {
    let score = |query, target| PaletteMatcher::new(query).score(target);
    assert_eq!(score("", "anything"), Some(0));
    assert_eq!(score("xyz", "split pane"), None);
    assert_eq!(score("longer", "abc"), None);
    assert!(score("splr", "split pane right").is_some());
    assert!(score("np", "new private").unwrap() > score("np", "unzip").unwrap());
    assert!(score("set", "settings").unwrap() > score("set", "split editor tab").unwrap());
    assert!(score("git log", "git log --oneline").is_some());
    assert_eq!(
        PaletteMatcher::new("ai").best(["close tab", "toggle ai agent"]),
        score("ai", "toggle ai agent")
    );
    assert_eq!(PaletteMatcher::new("zzz").best(["one", "two"]), None);
}

#[test]
fn file_targets_allow_live_suffix_input_and_clamp_positions() {
    for (input, query, line, column) in [
        ("  App.tsx ", "App.tsx", None, None),
        ("src/App.tsx:42", "src/App.tsx", Some(42), None),
        ("App.tsx:42:7", "App.tsx", Some(42), Some(7)),
        ("App.tsx:", "App.tsx", None, None),
        ("App.tsx:12:", "App.tsx", Some(12), None),
        ("a:0", "a", Some(1), None),
        ("a:99999999999", "a", Some(9_999_999), None),
        (r"C:\src\app.ts", r"C:\src\app.ts", None, None),
        (r"C:\src\app.ts:4:0", r"C:\src\app.ts", Some(4), Some(1)),
        ("notes:todo", "notes:todo", None, None),
        (":30", "", Some(30), None),
    ] {
        assert_eq!(
            parse_file_target(input),
            FileTarget {
                query: query.into(),
                line,
                column
            },
            "{input}"
        );
    }
}

#[test]
fn recent_boost_fades_and_preserves_order_for_ties() {
    fn paths(hits: &[(&str, u32)], recent: &[&str]) -> Vec<String> {
        let mut hits: Vec<_> = hits
            .iter()
            .map(|&(path, score)| PaletteFileHit {
                path: path.into(),
                name: path.into(),
                rel: path.into(),
                score,
                indices: vec![],
            })
            .collect();
        let recent: Vec<_> = recent.iter().map(|path| (*path).into()).collect();
        boost_recent(&mut hits, &recent);
        hits.into_iter().map(|hit| hit.path).collect()
    }
    assert_eq!(paths(&[("a", 90), ("b", 80)], &[]), ["a", "b"]);
    assert_eq!(paths(&[("a", 100), ("b", 90)], &["b"]), ["b", "a"]);
    assert_eq!(paths(&[("a", 100), ("b", 40)], &["b"]), ["a", "b"]);
    assert_eq!(
        paths(&[("a", 80), ("b", 80), ("c", 80)], &["c", "b"]),
        ["c", "b", "a"]
    );
    assert_eq!(paths(&[("a", 50), ("b", 50)], &["zzz"]), ["a", "b"]);
    assert_eq!(paths(&[("a", 100), ("b", 70)], &["b"]), ["a", "b"]);
}

#[test]
fn recent_paths_are_relative_within_their_root_and_keep_order() {
    assert_eq!(relative_to("/p/app/", "/p/app/src/a.ts"), "src/a.ts");
    assert_eq!(relative_to("/p/app", "/p/other/a.ts"), "/p/other/a.ts");
    assert_eq!(
        relative_to("/p/app", "/p/application/a.ts"),
        "/p/application/a.ts"
    );
    let recent = ["/p/a/x.ts".into(), "/p/y.ts".into(), "/p/z.ts".into()];
    let hits = recent_to_hits("/p", &recent, 2, false);
    assert_eq!(
        hits.iter()
            .map(|hit| (hit.rel.as_str(), hit.name.as_str()))
            .collect::<Vec<_>>(),
        [("a/x.ts", "x.ts"), ("y.ts", "y.ts")]
    );
}

#[test]
fn recent_file_rows_use_workspace_separator_rules() {
    let windows = recent_to_hits(r"C:\p\app", &[r"C:\p\app\src\a.ts".into()], 1, true);
    assert_eq!(windows[0].rel, "src/a.ts");
    assert_eq!(windows[0].name, "a.ts");

    let posix = recent_to_hits(r"/p\app", &[r"/p\app/a\b.ts".into()], 1, false);
    assert_eq!(posix[0].rel, r"a\b.ts");
    assert_eq!(posix[0].name, r"a\b.ts");
}

#[test]
fn highlights_filename_and_directory_using_scalar_offsets() {
    let text = |parts: &[PathSegment]| {
        parts
            .iter()
            .map(|seg| seg.text.as_str())
            .collect::<String>()
    };
    let hits = |parts: &[PathSegment]| {
        parts
            .iter()
            .filter(|seg| seg.hit)
            .map(|seg| seg.text.clone())
            .collect::<Vec<_>>()
    };
    let parts = path_parts("src/app/Main.tsx", &[0, 4, 8, 9]);
    assert_eq!(text(&parts.dir), "src/app");
    assert_eq!(text(&parts.name), "Main.tsx");
    assert_eq!(hits(&parts.dir), ["s", "a"]);
    assert_eq!(hits(&parts.name), ["Ma"]);
    let parts = path_parts("README.md", &[]);
    assert!(parts.dir.is_empty());
    assert_eq!(
        parts.name,
        [PathSegment {
            text: "README.md".into(),
            hit: false
        }]
    );
    assert_eq!(
        path_parts("dir/😀a.ts", &[4, 5]).name,
        [
            PathSegment {
                text: "😀a".into(),
                hit: true
            },
            PathSegment {
                text: ".ts".into(),
                hit: false
            },
        ]
    );
}

#[test]
fn ranks_commands_across_enabled_command_space_and_tab_actions() {
    fn action(id: &str, title: &str, group: &str, keywords: &[&str]) -> PaletteCommand {
        PaletteCommand {
            id: id.into(),
            title: title.into(),
            group: group.into(),
            keywords: keywords.iter().map(|kw| (*kw).into()).collect(),
        }
    }
    let ranked = rank_commands(
        vec![
            action("tab.activate.4", "Switch to Run", "Tabs", &["terminal"]),
            action("spaces.switch.8", "Switch to Runtime", "Spaces", &["wire"]),
            action("terminal.new", "Run command", "General", &[]),
            action("terminal.new", "Run command", "General", &[]),
            action("settings.open", "Settings", "General", &[]),
            action("settings.open", "Run", "Tabs", &[]),
        ],
        "Run",
        &HistorySnapshot::default(),
        &|| false,
    )
    .unwrap();
    assert_eq!(
        ranked,
        ["terminal.new", "tab.activate.4", "spaces.switch.8"]
    );
}

#[test]
fn keeps_theme_order_without_query_and_matches_names_or_ids() {
    let themes = vec![
        PaletteTheme {
            id: "sunset-orange".into(),
            name: "Evening".into(),
        },
        PaletteTheme {
            id: "chroma".into(),
            name: "Orange".into(),
        },
        PaletteTheme {
            id: "purple".into(),
            name: "Purple".into(),
        },
    ];
    assert_eq!(rank_themes(themes.clone(), ""), themes);
    assert_eq!(
        rank_themes(themes, "orange")
            .into_iter()
            .map(|t| t.id)
            .collect::<Vec<_>>(),
        ["chroma", "sunset-orange"]
    );
}

#[test]
fn command_usage_breaks_relevance_ties_and_orders_empty_queries() {
    use super::history::HistoryStore;

    let directory = tempfile::tempdir().unwrap();
    let store = HistoryStore::open(directory.path().join("history.json")).unwrap();
    store.record_use("most-recent", 30).unwrap();
    store.record_use("second-recent", 10).unwrap();
    store.record_use("weaker-match", 40).unwrap();
    let snapshot = store.snapshot();
    let actions = [
        ("second-recent", "Open terminal"),
        ("weaker-match", "Reopen terminal"),
        ("most-recent", "Open terminal"),
        ("unused", "Open terminal"),
    ];
    for (term, expected) in [
        (
            "",
            ["weaker-match", "most-recent", "second-recent", "unused"],
        ),
        (
            "open",
            ["most-recent", "second-recent", "unused", "weaker-match"],
        ),
    ] {
        let query = PaletteQuery {
            query: term.into(),
            commands: actions
                .iter()
                .map(|&(id, title)| PaletteCommand {
                    id: id.into(),
                    title: title.into(),
                    group: "General".into(),
                    keywords: Vec::new(),
                })
                .collect(),
            ..Default::default()
        };
        let plan = query.plan(false);
        let rows = query
            .rank(
                plan,
                PaletteSources {
                    root: None,
                    workspace: "local",
                    history: &snapshot,
                    files: Vec::new(),
                    content: Vec::new(),
                    shell_history: Vec::new(),
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(
            rows,
            PaletteRows::Commands {
                rows: expected.map(String::from).to_vec()
            }
        );
    }
}

#[test]
fn files_use_the_workspace_and_root_scope_for_recents_and_boosts() {
    use super::history::HistoryStore;

    let directory = tempfile::tempdir().unwrap();
    let store = HistoryStore::open(directory.path().join("history.json")).unwrap();
    // These roots have the same spelling in the two environments.
    store
        .record_recent_file("/work", "/work/local.rs", "local")
        .unwrap();
    store
        .record_recent_file("/work", "/work/sub/wsl.rs", "wsl:Ubuntu")
        .unwrap();
    store
        .record_recent_file("/other", "/other/wrong.rs", "wsl:Ubuntu")
        .unwrap();
    let snapshot = store.snapshot();

    let hit = |rel: &str, score| PaletteFileHit {
        path: format!("/work/{rel}"),
        rel: rel.into(),
        name: rel.rsplit('/').next().unwrap().into(),
        score,
        indices: Vec::new(),
    };
    for (term, expected) in [
        (":6", vec![hit("sub/wsl.rs", 0)]),
        ("rs", vec![hit("sub/wsl.rs", 85), hit("local.rs", 100)]),
    ] {
        let query = PaletteQuery {
            query: term.into(),
            base: PaletteBase::Files,
            ..Default::default()
        };
        let plan = query.plan(true);
        let rows = query
            .rank(
                plan,
                PaletteSources {
                    root: Some("/work"),
                    workspace: "wsl:Ubuntu",
                    history: &snapshot,
                    files: vec![hit("local.rs", 100), hit("sub/wsl.rs", 85)],
                    content: Vec::new(),
                    shell_history: Vec::new(),
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(
            rows,
            PaletteRows::Files {
                target: parse_file_target(term),
                rows: expected
            }
        );
    }
}

#[test]
fn exact_and_prefix_labels_beat_interior_matches_and_reward_case() {
    let mut matcher = PaletteMatcher::new("Run");
    let exact = matcher.score("Run").unwrap();
    let different_case = matcher.score("run").unwrap();
    let prefix = matcher.score("Runner").unwrap();
    let interior = matcher.score("Switch to Run").unwrap();
    assert!(exact > different_case);
    assert!(different_case > prefix);
    assert!(prefix > interior);
}

#[test]
fn fuzzy_queries_treat_pattern_operators_as_literals_and_match_unicode() {
    let mut matcher = PaletteMatcher::new("^ café!");
    assert!(matcher.score("Toggle ^ Café!").is_some());
    assert_eq!(matcher.score("Toggle Café!"), None);
    assert_eq!(matcher.score("Toggle ^ Cafe!"), None);
    assert_eq!(PaletteMatcher::new("a b").score("abc"), None);
    assert!(PaletteMatcher::new("öw").score("Öffne Welt").is_some());
    assert!(PaletteMatcher::new("e\u{301}").score("e\u{301}").is_some());
}
