use std::collections::HashSet;

use serde_json::json;

use super::*;

const V090: &[u8] = include_bytes!("fixtures/v0.9.0-spaces.json");
const MAIN: &[u8] = include_bytes!("fixtures/main-spaces.json");

fn from_json(value: Value) -> Workspace {
    load_workspace(&serde_json::to_vec(&value).unwrap()).unwrap()
}

fn disk_value(workspace: &Workspace) -> Value {
    serde_json::from_slice(&save_workspace(workspace).unwrap()).unwrap()
}

fn terminal(tab: &Tab) -> &TerminalTab {
    match &tab.kind {
        TabKind::Terminal(terminal) => terminal,
        kind => panic!("expected terminal, got {kind:?}"),
    }
}

fn launch(cwd: &str) -> BootOptions {
    BootOptions {
        explicit_launch_dir: Some(cwd.into()),
        launch_dir: Some("/ordinary".into()),
        home: Some("/home/example".into()),
        restored_home: Some("/restored".into()),
        ..BootOptions::default()
    }
}

#[test]
fn legacy_fixtures_restore_without_format_loss() {
    for bytes in [V090, MAIN] {
        let mut workspace = load_workspace(bytes).unwrap();
        assert!(workspace
            .spaces
            .iter()
            .flat_map(|space| &space.tabs)
            .all(|tab| tab.cold));
        assert_eq!(workspace.space_mru, [workspace.active_id.clone().unwrap()]);
        let mut expected: Value = serde_json::from_slice(bytes).unwrap();
        expected["schemaVersion"] = json!(1);
        for space in expected["spaces"].as_array_mut().unwrap() {
            for key in ["createdAt", "updatedAt"] {
                space[key] = json!(space[key].as_f64().unwrap());
            }
        }
        assert_eq!(disk_value(&workspace), expected);
        boot_workspace(&mut workspace, BootOptions::default()).unwrap();
        for space in &workspace.spaces {
            for tab in &space.tabs {
                let active = workspace.active_id.as_ref() == Some(&space.meta.id)
                    && space.active_tab_id == Some(tab.id);
                assert_eq!(tab.cold, !active);
            }
        }
        assert_eq!(disk_value(&workspace), expected);
        let upgraded = load_workspace(&serde_json::to_vec(&expected).unwrap()).unwrap();
        assert_eq!(disk_value(&upgraded), expected);
    }
}

#[test]
fn restore_derives_titles_and_regenerates_ids() {
    let workspace = load_workspace(V090).unwrap();
    let tabs = &workspace.spaces[0].tabs;
    assert_eq!(
        tabs.iter()
            .map(|tab| tab.title.as_str())
            .collect::<Vec<_>>(),
        ["Build", "config.json", "README.md", "localhost:5173"]
    );
    let tab = terminal(&tabs[0]);
    assert!(tab.blocks);
    assert_eq!(tab.custom_title.as_deref(), Some("Build"));
    assert_eq!(tab.cwd.as_deref(), Some("/Users/example/work/scripts"));
    assert!(matches!(
        tab.tree,
        PaneNode::Split {
            dir: SplitDir::Col,
            ..
        }
    ));
    match &tab.tree {
        PaneNode::Split { id, children, .. } => {
            let mut ids = children
                .iter()
                .flat_map(PaneNode::leaf_ids)
                .collect::<Vec<_>>();
            assert!(ids[0] < ids[1]);
            assert_eq!(ids[1], tab.active_leaf_id);
            ids.push(*id);
            ids.extend(tabs.iter().map(|tab| tab.id));
            assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(ids.iter().copied().collect::<HashSet<_>>().len(), ids.len());
        }
        _ => unreachable!(),
    }
    assert!(matches!(
        tabs[1].kind,
        TabKind::Editor {
            dirty: false,
            preview: false,
            override_language: None,
            ..
        }
    ));
    let serialized = disk_value(&workspace);
    let children = serialized["state:default"]["tabs"][0]["tree"]["children"]
        .as_array()
        .unwrap();
    assert_eq!(children[0].get("active"), None);
    assert_eq!(children[1]["active"], true);
    assert_eq!(children[1].get("id"), None);
}

#[test]
fn missing_local_paths_are_repaired_before_the_active_pane_is_restored() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    let local = &mut disk["state:default"]["tabs"];
    local[0]["tree"] = json!({
        "kind": "split", "dir": "row",
        "children": [
            {"kind": "leaf", "cwd": "C:/kept"},
            {"kind": "leaf", "cwd": "C:/Users/example", "active": true}
        ]
    });
    let bytes = serde_json::to_vec(&disk).unwrap();
    let restored = load_workspace_with_local_dirs(&bytes, |dir| {
        assert!(dir.starts_with("C:/"), "only local directories are probed");
        Some(if dir == "C:/kept" {
            dir
        } else {
            "C:/home".into()
        })
    })
    .unwrap();
    let space = &restored.spaces[0];
    assert_eq!(space.meta.root.as_deref(), Some("C:/home"));
    let tab = &space.tabs[0];
    let term = terminal(tab);
    assert_eq!(term.cwd.as_deref(), Some("C:/home"));
    assert_eq!(term.tree.leaf_cwd(term.active_leaf_id), Some("C:/home"));
    assert_eq!(tab.title, "home");
    let saved = disk_value(&restored);
    assert_eq!(
        saved["state:default"]["tabs"][0]["tree"]["children"][0]["cwd"],
        "C:/kept"
    );
    assert_eq!(
        saved["state:default"]["tabs"][1],
        disk["state:default"]["tabs"][1]
    );
    assert_eq!(saved["state:sp-example"], disk["state:sp-example"]);
    assert_eq!(saved["spaces"][1]["root"], disk["spaces"][1]["root"]);
    assert_eq!(
        disk_value(&load_workspace(&save_workspace(&restored).unwrap()).unwrap()),
        saved
    );
}

#[test]
fn a_missing_active_directory_never_inherits_a_siblings_path() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    let tree = &mut disk["state:default"]["tabs"][0]["tree"];
    *tree = json!({
        "kind": "split", "dir": "row",
        "children": [
            {"kind": "leaf", "cwd": "C:/kept"},
            {"kind": "leaf", "cwd": "C:/gone", "active": true}
        ]
    });
    let bytes = serde_json::to_vec(&disk).unwrap();
    let restored =
        load_workspace_with_local_dirs(&bytes, |dir| (dir != "C:/gone").then_some(dir)).unwrap();
    let tab = &restored.spaces[0].tabs[0];
    let term = terminal(tab);
    assert_eq!(term.active_leaf_id, term.tree.leaf_ids()[1]);
    assert!(term.cwd.is_none());
    assert_eq!(tab.title, "shell");

    let mut saved = disk_value(&restored);
    let reopened = from_json(saved.clone());
    assert!(terminal(&reopened.spaces[0].tabs[0]).cwd.is_none());

    saved["state:default"]["tabs"][0]["tree"]["children"][1]["active"] = json!(false);
    let unmarked = from_json(saved);
    assert_eq!(
        terminal(&unmarked.spaces[0].tabs[0]).cwd.as_deref(),
        Some("C:/kept")
    );
}

#[test]
fn recovery_without_a_home_keeps_custom_titles_and_clears_stale_paths() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    disk["state:default"]["tabs"][0]["customTitle"] = json!("Build");
    let mut restored =
        load_workspace_with_local_dirs(&serde_json::to_vec(&disk).unwrap(), |_| None).unwrap();
    let space = &restored.spaces[0];
    assert!(space.meta.root.is_none());
    let tab = &space.tabs[0];
    assert_eq!(tab.title, "Build");
    assert!(terminal(tab).cwd.is_none());
    assert!(restored_cwds(&restored)
        .iter()
        .all(|(env, _)| *env != WorkspaceEnv::Local));

    boot_workspace(&mut restored, launch("C:/new")).unwrap();
    let local = &restored.spaces[0];
    let selected = local
        .tabs
        .iter()
        .find(|tab| Some(tab.id) == local.active_tab_id)
        .unwrap();
    assert_eq!(terminal(selected).cwd.as_deref(), Some("C:/new"));
}

#[test]
fn restored_cwds_keep_environment_context() {
    let workspace = load_workspace(MAIN).unwrap();
    assert_eq!(
        restored_cwds(&workspace),
        [
            (WorkspaceEnv::Local, "C:/Users/example".into()),
            (
                WorkspaceEnv::Wsl {
                    distro: "Ubuntu".into()
                },
                "/home/example/src".into()
            ),
            (
                WorkspaceEnv::Wsl {
                    distro: "Ubuntu".into()
                },
                "/home/example/src/project".into()
            ),
        ]
    );
}

#[test]
fn skips_corrupted_tabs_and_collapses_empty_and_singleton_splits() {
    let mut disk: Value = serde_json::from_slice(V090).unwrap();
    disk["state:default"]["tabs"] = json!([
        null, {"kind":"unknown"}, {"kind":"editor"}, {"kind":"terminal","tree":null},
        {"kind":"terminal","tree":{"kind":"split","dir":"col","children":[]}},
        {"kind":"terminal","tree":{"kind":"split","dir":"row","children":[{"kind":"leaf","cwd":"/one"}]}}
    ]);
    disk["state:default"]["activeTabIndex"] = json!(99);
    let workspace = from_json(disk.clone());
    let space = &workspace.spaces[0];
    assert_eq!(space.tabs.len(), 2);
    assert_eq!(space.active_tab_id, Some(space.tabs[0].id));
    for (tab, cwd) in space.tabs.iter().zip([None, Some("/one")]) {
        let terminal = terminal(tab);
        assert_eq!(terminal.tree.leaf_ids(), [terminal.active_leaf_id]);
        assert_eq!(terminal.cwd.as_deref(), cwd);
    }

    for invalid in [Value::Null, json!([]), json!({})] {
        disk["state:default"]["tabs"] = invalid;
        assert!(from_json(disk.clone()).spaces[0].tabs.is_empty());
    }
}

#[test]
fn private_and_transient_tabs_do_not_replace_the_previous_disk_selection() {
    let mut workspace = load_workspace(V090).unwrap();
    let preview_id = workspace.spaces[0].tabs[3].id;
    workspace.spaces[0].remember_tab(preview_id);
    let saved = active_tab_ids(&workspace);
    assert_eq!(saved, [("default".to_owned(), Some(preview_id))]);
    let private = workspace
        .fresh_terminal(Some("/private".into()), false, true, true)
        .unwrap();
    let original_ed = workspace.spaces[0].tabs[1].id;
    let private_id = private.id;
    let diff = Tab {
        id: workspace.alloc_tab_id().unwrap(),
        title: "diff".into(),
        cold: false,
        kind: TabKind::GitDiff {
            path: "/repo/file".into(),
            repo_root: "/repo".into(),
            mode: super::super::GitDiffMode::Staged,
            original_path: None,
            preview: true,
        },
    };
    let diff_id = diff.id;
    let space = &mut workspace.spaces[0];
    space.tabs.insert(0, private);
    space.tabs.push(diff);
    space.tabs.swap(1, 4);
    space.remember_tab(private_id);
    record_saved_active_tab_ids(&mut workspace, saved);
    let disk = disk_value(&workspace);
    assert_eq!(disk["state:default"]["activeTabIndex"], 0);
    let tabs = disk["state:default"]["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 4);
    assert_eq!(tabs[1]["kind"], "editor");
    workspace.spaces[0].remember_tab(diff_id);
    assert_eq!(disk_value(&workspace), disk);
    workspace.spaces[0].remember_tab(original_ed);
    assert_eq!(disk_value(&workspace)["state:default"]["activeTabIndex"], 1);
}

#[test]
fn round_trips_split_ratios_and_falls_back_to_equal_for_bad_values() {
    let mut disk: Value = serde_json::from_slice(V090).unwrap();
    let tree = &mut disk["state:default"]["tabs"][0]["tree"];
    tree["ratios"] = json!([0.25, 0.75]);
    let workspace = from_json(disk.clone());
    assert_eq!(
        disk_value(&workspace)["state:default"]["tabs"][0]["tree"]["ratios"],
        json!([0.25, 0.75])
    );

    disk["state:default"]["tabs"][0]["tree"]["ratios"] = json!([0.0, 1.0]);
    let workspace = from_json(disk);
    let tree = &terminal(&workspace.spaces[0].tabs[0]).tree;
    assert!(matches!(tree, PaneNode::Split { ratios, .. } if ratios == &[0.5, 0.5]));
}

#[test]
fn active_space_resolves_saved_missing_and_unknown_ids() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    for (id, expected, env) in [
        (
            json!("sp-example"),
            Some("sp-example"),
            WorkspaceEnv::Wsl {
                distro: "Ubuntu".into(),
            },
        ),
        (json!(null), Some("default"), WorkspaceEnv::Local),
        (json!("unknown"), Some("default"), WorkspaceEnv::Local),
    ] {
        disk["activeId"] = id;
        let workspace = from_json(disk.clone());
        assert_eq!(workspace.active_id.as_deref(), expected);
        let active = workspace
            .spaces
            .iter()
            .find(|space| Some(space.meta.id.as_str()) == expected)
            .unwrap();
        assert_eq!(active.meta.env, env);
    }
    disk["spaces"].as_array_mut().unwrap().remove(0);
    assert!(matches!(
        from_json(disk).spaces[0].meta.env,
        WorkspaceEnv::Wsl { .. }
    ));
    assert!(from_json(json!({ "spaces": [], "activeId": "unknown" }))
        .active_id
        .is_none());
}

#[test]
fn restored_home_and_local_fallback_follow_space_environment() {
    let wsl = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    let local = WorkspaceEnv::Local;
    assert_eq!(
        fresh_tab_cwd(
            &wsl,
            Some("/home/example".into()),
            Some("C:/work".into()),
            Some("C:/Users/example".into())
        )
        .as_deref(),
        Some("/home/example")
    );
    assert_eq!(
        fresh_tab_cwd(
            &wsl,
            None,
            Some("C:/work".into()),
            Some("C:/Users/example".into())
        ),
        None
    );
    assert_eq!(
        fresh_tab_cwd(
            &local,
            None,
            Some("C:/work".into()),
            Some("C:/Users/example".into())
        )
        .as_deref(),
        Some("C:/work")
    );
    assert_eq!(
        fresh_tab_cwd(&local, None, None, Some("C:/Users/example".into())).as_deref(),
        Some("C:/Users/example")
    );
    assert_eq!(fresh_tab_cwd(&local, None, None, None), None);
}

#[test]
fn explicit_launch_overrides_restored_editor_or_opens_in_empty_space() {
    let mut workspace = load_workspace(V090).unwrap();
    let initial_count = workspace.spaces[0].tabs.len();
    boot_workspace(&mut workspace, launch("D:/work")).unwrap();
    let space = &workspace.spaces[0];
    assert_eq!(space.tabs.len(), initial_count + 1);
    let tab = space.tabs.last().unwrap();
    assert_eq!(Some(tab.id), space.active_tab_id);
    assert_eq!(terminal(tab).cwd.as_deref(), Some("D:/work"));
    assert_eq!(space.persisted_active_tab_id, Some(tab.id));

    workspace.spaces[0].tabs.clear();
    boot_workspace(&mut workspace, launch(r"/tmp/my\project")).unwrap();
    assert_eq!(
        terminal(&workspace.spaces[0].tabs[0]).cwd.as_deref(),
        Some(r"/tmp/my\project")
    );
}

#[test]
fn explicit_launch_reuses_terminal_by_active_leaf_in_the_active_space() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    disk["activeId"] = json!("default");
    disk["spaces"][1]["env"] = json!({"kind":"local"});
    disk["state:default"]["tabs"][0]["tree"] = json!({
        "kind":"split","dir":"row","children":[
            {"kind":"leaf","cwd":"/inactive"},
            {"kind":"leaf","cwd":"/matching","active":true}
        ]
    });
    disk["state:sp-example"]["tabs"][0]["tree"] =
        json!({"kind":"leaf","cwd":"/inactive","active":true});
    let mut workspace = from_json(disk);
    let matching_id = workspace.spaces[0].tabs[0].id;
    boot_workspace(&mut workspace, launch("/matching/")).unwrap();
    assert_eq!(workspace.spaces[0].active_tab_id, Some(matching_id));
    assert_eq!(workspace.spaces[0].tabs.len(), 2);

    boot_workspace(&mut workspace, launch("/inactive")).unwrap();
    assert_eq!(workspace.spaces[0].tabs.len(), 3);
    assert_eq!(workspace.spaces[1].tabs.len(), 1);
}

#[test]
fn launch_matching_preserves_literal_posix_backslashes_and_drive_roots() {
    for (saved, target, same) in [
        (r"D:\work\", "D:/work", true),
        ("D:\\", "D:/", true),
        (r"\\server\share\", "//server/share", true),
        ("/home/project/", "/home/project", true),
        ("D:", "D:/", false),
        ("D:/", "E:/", false),
        ("/home/Project", "/home/project", false),
        (r"/home/a\b", "/home/a/b", false),
        (r"//home/a\b", "//home/a/b", false),
    ] {
        assert_eq!(
            comparable_cwd(saved) == comparable_cwd(target),
            same,
            "{saved} and {target}"
        );
    }
}

#[test]
fn ordinary_boot_preserves_active_tab_and_explicit_launch_uses_local_space() {
    let mut local = load_workspace(V090).unwrap();
    let local_id = local.spaces[0].active_tab_id;
    boot_workspace(
        &mut local,
        BootOptions {
            launch_dir: Some("/ordinary".into()),
            ..BootOptions::default()
        },
    )
    .unwrap();
    assert_eq!(local.spaces[0].active_tab_id, local_id);
    assert_eq!(local.spaces[0].tabs.len(), 4);
    let mut wsl = load_workspace(MAIN).unwrap();
    let wsl_id = wsl.spaces[1].active_tab_id;
    boot_workspace(&mut wsl, launch("D:/work")).unwrap();
    assert_eq!(wsl.spaces[1].active_tab_id, wsl_id);
    assert_eq!(wsl.spaces[1].tabs.len(), 1);
    assert_eq!(wsl.active_id(), Some(DEFAULT_SPACE_ID));
    let local = &wsl.spaces[0];
    assert_eq!(
        terminal(local.tabs.last().unwrap()).cwd.as_deref(),
        Some("D:/work")
    );
    assert_eq!(local.active_tab_id, local.tabs.last().map(|tab| tab.id));
}

#[test]
fn empty_store_boot_creates_a_default_space_and_terminal() {
    let mut workspace = from_json(json!({}));
    boot_workspace(&mut workspace, launch("D:/work")).unwrap();
    assert_eq!(workspace.active_id.as_deref(), Some(DEFAULT_SPACE_ID));
    let space = &workspace.spaces[0];
    assert_eq!(space.meta.name, "Default");
    assert_eq!(space.meta.root.as_deref(), Some("D:/work"));
    assert_eq!(terminal(&space.tabs[0]).cwd.as_deref(), Some("D:/work"));
    assert_eq!(space.active_tab_id, Some(space.tabs[0].id));
}

#[test]
fn unknown_schema_is_rejected() {
    assert!(matches!(
        load_workspace(br#"{"schemaVersion":2,"spaces":[]}"#),
        Err(PersistenceError::UnsupportedVersion(_))
    ));
}

#[test]
fn invalid_space_metadata_or_unrecognized_store_cannot_seed_defaults() {
    let original: Value = serde_json::from_slice(V090).unwrap();
    for store in [
        json!({"settings": {}}),
        json!({"activeId": "default"}),
        json!({"schemaVersion": 1}),
        json!({"spaces": null}),
        json!({"spaces": [{"id": "default"}]}),
        json!({"spaces": [], "settings": {}}),
        json!({"spaces": [original["spaces"][0].clone(), original["spaces"][0].clone()]}),
    ] {
        let bytes = serde_json::to_vec(&store).unwrap();
        assert!(load_workspace(&bytes).is_err(), "{store}");
    }
}

#[test]
fn explicit_launch_creates_a_local_space_if_only_wsl_is_restored() {
    let mut workspace = load_workspace(MAIN).unwrap();
    workspace.spaces.remove(0);
    let wsl = workspace.spaces[0].clone();
    boot_workspace(&mut workspace, launch("D:/work")).unwrap();
    assert_eq!(workspace.spaces[0], wsl);
    let local = &workspace.spaces[1];
    assert_eq!(workspace.active_id(), Some(local.meta.id.as_str()));
    assert_eq!(local.meta.env, WorkspaceEnv::Local);
    assert_eq!(terminal(&local.tabs[0]).cwd.as_deref(), Some("D:/work"));
}

#[test]
fn inactive_space_saves_the_selected_id_at_its_new_position() {
    let mut workspace = load_workspace(MAIN).unwrap();
    let local = &mut workspace.spaces[0];
    let editor = local.active_tab_id.unwrap();
    local.tabs.swap(0, 1);
    let disk = disk_value(&workspace);
    assert_eq!(disk["state:default"]["activeTabIndex"], 0);
    assert_eq!(
        active_tab_ids(&workspace)[0],
        ("default".into(), Some(editor))
    );
    let restored = from_json(disk);
    let local = &restored.spaces[0];
    assert!(matches!(local.tabs[0].kind, TabKind::Editor { .. }));
    assert_eq!(local.active_tab_id, Some(local.tabs[0].id));
}
