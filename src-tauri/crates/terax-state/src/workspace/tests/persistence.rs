use std::collections::HashSet;

use serde_json::json;

use super::super::pane::{PaneAction, PaneDirection};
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
fn legacy_fixtures_upgrade_once_and_reopen_without_format_loss() {
    for bytes in [V090, MAIN] {
        let mut workspace = load_workspace(bytes).unwrap();
        assert!(workspace
            .spaces
            .iter()
            .flat_map(|space| &space.tabs)
            .all(|tab| tab.cold));
        assert_eq!(workspace.space_mru, [workspace.active_id.clone().unwrap()]);
        let mut original: Value = serde_json::from_slice(bytes).unwrap();
        for space in original["spaces"].as_array_mut().unwrap() {
            for key in ["createdAt", "updatedAt"] {
                space[key] = json!(space[key].as_f64().unwrap());
            }
        }
        let upgraded = disk_value(&workspace);
        assert_eq!(upgraded["schemaVersion"], 1);
        assert_eq!(upgraded["spaces"], original["spaces"]);
        assert_eq!(upgraded["activeId"], original["activeId"]);
        if bytes == V090 {
            assert_eq!(upgraded["state:default"]["activeTabIndex"], 2);
            assert_eq!(
                upgraded["state:default"]["tabs"].as_array().unwrap()[2..],
                original["state:default"]["tabs"].as_array().unwrap()[1..]
            );
        } else {
            assert_eq!(upgraded["state:default"], original["state:default"]);
        }
        boot_workspace(&mut workspace, BootOptions::default()).unwrap();
        let warm: Vec<_> = workspace
            .spaces
            .iter()
            .enumerate()
            .flat_map(|(i, space)| {
                space
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| !tab.cold)
                    .map(move |(j, _)| (i, j))
            })
            .collect();
        if bytes == V090 {
            assert_eq!(warm, [(0, 2)]);
        } else {
            assert_eq!(warm, [(1, 0), (1, 1), (1, 2)]);
        }
        assert_eq!(disk_value(&workspace), upgraded);
        assert_eq!(disk_value(&from_json(upgraded.clone())), upgraded);
    }
}

#[test]
fn restore_derives_titles_and_regenerates_ids() {
    let workspace = load_workspace(V090).unwrap();
    let space = &workspace.spaces[0];
    let tabs = &space.tabs;
    assert_eq!(
        tabs.iter()
            .map(|tab| tab.title.as_str())
            .collect::<Vec<_>>(),
        [
            "Build",
            "Build",
            "config.json",
            "README.md",
            "localhost:5173"
        ]
    );
    let mut ids: HashSet<_> = tabs.iter().map(|tab| tab.id).collect();
    assert_eq!(ids.len(), tabs.len());
    for (tab, cwd) in tabs
        .iter()
        .zip(["/Users/example/work", "/Users/example/work/scripts"])
    {
        let terminal = terminal(tab);
        assert!(terminal.blocks);
        assert_eq!(terminal.custom_title.as_deref(), Some("Build"));
        assert_eq!(terminal.cwd.as_deref(), Some(cwd));
        assert_eq!(terminal.tree.leaf_ids(), [terminal.active_leaf_id]);
        assert!(ids.insert(terminal.active_leaf_id));
    }
    let group = &space.tab_groups[0];
    assert_eq!(group.active_tab_id, tabs[1].id);
    let Some(crate::workspace::WorkspaceLayout::Split {
        id,
        dir: SplitDir::Col,
        ..
    }) = &group.layout
    else {
        panic!("missing column split")
    };
    assert!(ids.insert(*id));
    assert!(matches!(
        tabs[2].kind,
        TabKind::Editor {
            dirty: false,
            preview: false,
            override_language: None,
            ..
        }
    ));
    let serialized = disk_value(&workspace);
    for index in 0..2 {
        let tree = &serialized["state:default"]["tabs"][index]["tree"];
        assert_eq!(tree["kind"], "leaf");
        assert_eq!(tree["active"], true);
        assert_eq!(tree.get("id"), None);
    }
    assert_eq!(
        serialized["state:default"]["tabGroups"][0]["layout"].get("id"),
        None
    );
}

#[test]
fn restore_skips_an_inactive_root_unused_by_its_terminals() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    disk["spaces"][0]["root"] = json!("/offline/project");
    disk["state:default"]["tabs"][0]["tree"]["cwd"] = json!("/shell");
    disk["spaces"][1]["env"] = json!({"kind": "local"});
    disk["spaces"][1]["root"] = json!("/gone");
    disk["state:sp-example"]["tabs"] = json!([]);
    let mut checked = HashSet::new();
    let restored = load_workspace_with_local_dirs(&serde_json::to_vec(&disk).unwrap(), |dir| {
        checked.insert(dir.clone());
        Some(if dir == "/gone" { "/home".into() } else { dir })
    })
    .unwrap();

    assert_eq!(
        checked,
        HashSet::from(["/gone".to_owned(), "/shell".to_owned()])
    );
    assert_eq!(
        restored.spaces[0].meta.root.as_deref(),
        Some("/offline/project")
    );
    assert_eq!(restored.spaces[1].meta.root.as_deref(), Some("/home"));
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
    // A legacy split is promoted to a group of one terminal per leaf.
    let tab = &space.tabs[1];
    assert_eq!(space.tab_groups[0].active_tab_id, tab.id);
    assert_eq!(terminal(&space.tabs[0]).cwd.as_deref(), Some("C:/kept"));
    let term = terminal(tab);
    assert_eq!(term.cwd.as_deref(), Some("C:/home"));
    assert_eq!(term.tree.leaf_cwd(term.active_leaf_id), Some("C:/home"));
    assert_eq!(tab.title, "home");
    let saved = disk_value(&restored);
    assert_eq!(saved["state:default"]["tabs"][0]["tree"]["cwd"], "C:/kept");
    assert_eq!(
        saved["state:default"]["tabs"][2],
        disk["state:default"]["tabs"][1]
    );
    let untouched = disk_value(&load_workspace(&bytes).unwrap());
    assert_eq!(saved["state:sp-example"], untouched["state:sp-example"]);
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
    let space = &restored.spaces[0];
    let tab = &space.tabs[1];
    assert_eq!(space.tab_groups[0].active_tab_id, tab.id);
    assert_eq!(terminal(&space.tabs[0]).cwd.as_deref(), Some("C:/kept"));
    let term = terminal(tab);
    assert_eq!(term.tree.leaf_ids(), [term.active_leaf_id]);
    assert!(term.cwd.is_none());
    assert_eq!(tab.title, "shell");

    let reopened = from_json(disk_value(&restored));
    assert!(terminal(&reopened.spaces[0].tabs[1]).cwd.is_none());

    disk["state:default"]["tabs"][0]["tree"]["children"][1]["active"] = json!(false);
    let unmarked = from_json(disk);
    assert_eq!(
        unmarked.spaces[0].tab_groups[0].active_tab_id,
        unmarked.spaces[0].tabs[0].id
    );
    assert_eq!(
        terminal(&unmarked.spaces[0].tabs[0]).cwd.as_deref(),
        Some("C:/kept")
    );
}

#[test]
fn restoring_an_ended_session_preserves_its_original_folder() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    disk["activeId"] = json!("default");
    let tree = &mut disk["state:default"]["tabs"][0]["tree"];
    *tree = json!({
        "kind": "leaf", "cwd": "C:/gone", "active": true, "agent": "codex:session-1"
    });
    let bytes = serde_json::to_vec(&disk).unwrap();
    let restored = load_workspace_with_local_dirs(&bytes, |_| Some("C:/home".into())).unwrap();
    let space = &restored.spaces[0];
    assert_eq!(space.meta.root.as_deref(), Some("C:/home"));
    let pane = terminal(&space.tabs[0]);
    assert!(restored.pane_agent(pane.active_leaf_id).is_some());
    assert_eq!(pane.tree.leaf_cwd(pane.active_leaf_id), Some("C:/gone"));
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
    let preview_id = workspace.spaces[0].tabs[4].id;
    workspace.spaces[0].remember_tab(preview_id);
    let saved = active_tab_ids(&workspace);
    assert_eq!(saved, [("default".to_owned(), Some(preview_id))]);
    let private = workspace
        .fresh_terminal(Some("/private".into()), false, true, true)
        .unwrap();
    let original_ed = workspace.spaces[0].tabs[2].id;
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
    space.tabs.swap(1, 5);
    space.remember_tab(private_id);
    record_saved_active_tab_ids(&mut workspace, saved);
    let disk = disk_value(&workspace);
    assert_eq!(disk["state:default"]["activeTabIndex"], 0);
    let tabs = disk["state:default"]["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 5);
    assert_eq!(tabs[2]["kind"], "editor");
    workspace.spaces[0].remember_tab(diff_id);
    assert_eq!(disk_value(&workspace), disk);
    workspace.spaces[0].remember_tab(original_ed);
    assert_eq!(disk_value(&workspace)["state:default"]["activeTabIndex"], 2);
}

#[test]
fn round_trips_split_ratios_and_falls_back_to_equal_for_bad_values() {
    let mut disk: Value = serde_json::from_slice(V090).unwrap();
    let tree = &mut disk["state:default"]["tabs"][0]["tree"];
    tree["ratios"] = json!([0.25, 0.75]);
    let workspace = from_json(disk.clone());
    assert_eq!(
        disk_value(&workspace)["state:default"]["tabGroups"][0]["layout"]["ratios"],
        json!([0.25, 0.75])
    );

    disk["state:default"]["tabs"][0]["tree"]["ratios"] = json!([0.0, 1.0]);
    let workspace = from_json(disk);
    assert_eq!(
        disk_value(&workspace)["state:default"]["tabGroups"][0]["layout"]["ratios"],
        json!([0.5, 0.5])
    );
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
fn explicit_launch_reuses_either_migrated_terminal_in_the_active_space() {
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
    let inactive = workspace.spaces[0].tabs[0].id;
    let matching_id = workspace.spaces[0].tabs[1].id;
    boot_workspace(&mut workspace, launch("/matching/")).unwrap();
    assert_eq!(workspace.spaces[0].active_tab_id, Some(matching_id));
    assert_eq!(workspace.spaces[0].tabs.len(), 3);

    boot_workspace(&mut workspace, launch("/inactive")).unwrap();
    assert_eq!(workspace.spaces[0].active_tab_id, Some(inactive));
    assert_eq!(workspace.spaces[0].tabs.len(), 3);
    assert_eq!(workspace.spaces[1].tabs.len(), 1);
    open_live_directory(&mut workspace, "/matching".into(), 1.0).unwrap();
    assert_eq!(workspace.spaces[0].tabs.len(), 4);
    assert_ne!(workspace.spaces[0].active_tab_id, Some(matching_id));
}

#[test]
fn live_launch_creates_only_one_terminal_in_the_first_local_space() {
    let mut workspace = Workspace::new();
    boot_workspace(
        &mut workspace,
        BootOptions {
            default_env: WorkspaceEnv::Wsl {
                distro: "Ubuntu".into(),
            },
            ..BootOptions::default()
        },
    )
    .unwrap();
    open_live_directory(&mut workspace, "D:/work".into(), 1.0).unwrap();
    let local = &workspace.spaces[1];
    assert_eq!(local.meta.env, WorkspaceEnv::Local);
    assert_eq!(workspace.active_id(), Some(local.meta.id.as_str()));
    assert_eq!(local.tabs.len(), 1);
    assert_eq!(terminal(&local.tabs[0]).cwd.as_deref(), Some("D:/work"));
    assert_eq!(local.active_tab_id, Some(local.tabs[0].id));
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
    assert_eq!(local.spaces[0].tabs.len(), 5);
    let mut wsl = load_workspace(MAIN).unwrap();
    let wsl_id = wsl.spaces[1].active_tab_id;
    boot_workspace(&mut wsl, launch("D:/work")).unwrap();
    assert_eq!(wsl.spaces[1].active_tab_id, wsl_id);
    assert_eq!(wsl.spaces[1].tabs.len(), 3);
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

#[test]
fn broken_metadata_does_not_remove_tabs_or_shift_members_past_bad_records() {
    let mut disk: Value = serde_json::from_slice(V090).unwrap();
    let state = &mut disk["state:default"];
    state["tabs"].as_array_mut().unwrap().insert(1, Value::Null);
    state["activeTabIndex"] = json!(3);
    state["tabGroups"] = json!([
        null, {"tabIndexes":"bad"},
        {"tabIndexes":[1,2],"activeTabIndex":2},
        {"tabIndexes":[0,0],"activeTabIndex":0},
        {"tabIndexes":[3,9],"activeTabIndex":3},
        {"tabIndexes":[4,2],"activeTabIndex":4},
        {"tabIndexes":[0,4],"activeTabIndex":0},
        {"tabIndexes":[0,3],"activeTabIndex":0}
    ]);
    let ws = from_json(disk);
    let view = ws.space_view("default").unwrap();
    let tabs = view.tabs;
    assert_eq!(tabs.len(), 4);
    assert_eq!(view.active_tab_id, Some(tabs[2].id));
    assert_eq!(view.tab_groups.len(), 2);
    assert_eq!(view.tab_groups[0].tabs, [tabs[0].id, tabs[2].id]);
    assert_eq!(view.tab_groups[0].active_tab_id, tabs[2].id);
    assert_eq!(view.tab_groups[1].tabs, [tabs[1].id, tabs[3].id]);
    assert_eq!(view.tab_groups[1].active_tab_id, tabs[3].id);
}

#[test]
fn broken_space_selection_uses_the_first_workspaces_remembered_tab() {
    let mut disk: Value = serde_json::from_slice(V090).unwrap();
    let state = &mut disk["state:default"];
    state["tabs"][2] = Value::Null;
    state["tabGroups"] = json!([{"tabIndexes":[0,1],"activeTabIndex":1}]);
    for invalid in [json!(99), json!(2), Value::Null] {
        disk["state:default"]["activeTabIndex"] = invalid;
        let mut ws = from_json(disk.clone());
        boot_workspace(&mut ws, BootOptions::default()).unwrap();
        let view = ws.space_view("default").unwrap();
        assert_eq!(view.active_tab_id, Some(view.tabs[1].id));
        assert_eq!(view.tab_groups[0].active_tab_id, view.tabs[1].id);
        assert!(view.tabs[0].cold);
        assert_eq!(terminal(&view.tabs[0]).tree.leaf_ids().len(), 2);
        assert!(!view.tabs[1].cold);
    }
}

#[test]
fn legacy_group_expands_in_place_and_reopens_as_individual_tabs() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    let state = &mut disk["state:sp-example"];
    let tree = state["tabs"][0].take();
    let editor = json!({"kind":"editor", "path":"/repo/file"});
    state["tabs"] = json!([editor, null, tree, {"kind":"preview", "url":"https://example.test"}]);
    state["activeTabIndex"] = json!(2);
    state["tabGroups"] = json!([{"tabIndexes":[0,2,3], "activeTabIndex":0}]);
    let mut ws = from_json(disk);
    boot_workspace(&mut ws, BootOptions::default()).unwrap();
    let view = ws.space_view("sp-example").unwrap();
    assert_eq!(view.tabs.len(), 5);
    assert_eq!(view.active_tab_id, Some(view.tabs[1].id));
    assert_eq!(
        view.tabs.iter().map(|tab| tab.cold).collect::<Vec<_>>(),
        [true, false, false, false, true]
    );
    let disk = disk_value(&ws);
    let state = &disk["state:sp-example"];
    assert_eq!(state["activeTabIndex"], 1);
    assert_eq!(state["tabGroups"][0]["tabIndexes"], json!([0, 1, 2, 3, 4]));
    assert_eq!(
        state["tabGroups"][0]["layout"]["children"][0]["tabIndexes"],
        json!([0, 1, 4])
    );
    for index in 1..=3 {
        assert_eq!(state["tabs"][index]["tree"]["kind"], "leaf");
    }
    assert_eq!(disk_value(&from_json(disk.clone())), disk);
}

#[test]
fn invalid_optional_layout_keeps_the_flat_group_and_saved_selection() {
    let store = disk_value(&load_workspace(MAIN).unwrap());
    let saved = &store["state:sp-example"]["tabGroups"][0]["layout"];
    for invalid in [
        Value::Null,
        json!({"kind":"future"}),
        {
            let mut layout = saved.clone();
            layout["children"][0]["tabIndexes"] = json!([0, 2]);
            layout
        },
        {
            let mut layout = saved.clone();
            layout["children"][0]["activeTabIndex"] = json!(1);
            layout
        },
        {
            let mut layout = saved.clone();
            layout["ratios"] = json!([0, 1]);
            layout
        },
    ] {
        let mut disk = store.clone();
        disk["state:sp-example"]["tabGroups"][0]["layout"] = invalid;
        let restored = from_json(disk);
        let view = restored.space_view("sp-example").unwrap();
        assert_eq!(view.tabs.len(), 3);
        assert_eq!(view.tab_groups.len(), 1);
        let group = &view.tab_groups[0];
        assert_eq!(
            group.tabs,
            view.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>()
        );
        assert_eq!(view.active_tab_id, Some(group.active_tab_id));
        assert!(group.layout.is_none());
    }
}

#[test]
fn legacy_splits_promote_only_the_selected_tree_without_revealing_hidden_shells() {
    let mut disk: Value = serde_json::from_slice(V090).unwrap();
    let state = &mut disk["state:default"];
    let mut hidden = state["tabs"][0].take();
    hidden["tree"]["ratios"] = json!([0.25, 0.75]);
    let mut active = hidden.clone();
    active["tree"]["dir"] = json!("row");
    state["tabs"] = json!([hidden, active]);
    state["activeTabIndex"] = json!(1);
    state["tabGroups"] = json!([{"tabIndexes":[0,1],"activeTabIndex":1}]);
    let mut ws = from_json(disk);
    boot_workspace(&mut ws, BootOptions::default()).unwrap();
    let view = ws.space_view("default").unwrap();
    assert_eq!(view.tabs.len(), 3);
    assert_eq!(view.active_tab_id, Some(view.tabs[2].id));
    assert!(view.tabs[0].cold);
    assert_eq!(terminal(&view.tabs[0]).tree.leaf_ids().len(), 2);
    assert_eq!(view.tabs.iter().filter(|tab| !tab.cold).count(), 2);
    let upgraded = disk_value(&ws);
    let state = &upgraded["state:default"];
    assert_eq!(state["tabs"][0], hidden);
    assert_eq!(state["tabGroups"][0]["layout"]["dir"], "row");
    assert_eq!(
        state["tabGroups"][0]["layout"]["ratios"],
        json!([0.25, 0.75])
    );
    assert_eq!(disk_value(&from_json(upgraded.clone())), upgraded);
}

#[test]
fn malformed_or_overcommitted_card_layout_preserves_nested_trees_in_one_card() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    let state = &mut disk["state:sp-example"];
    let tree = state["tabs"][0].take();
    state["tabs"] = json!([tree, tree]);
    let layout = json!({"kind":"split","dir":"col","ratios":[0.5,0.5],"children":[
        {"kind":"card","tabIndexes":[0],"activeTabIndex":0},
        {"kind":"card","tabIndexes":[1],"activeTabIndex":1}
    ]});
    for metadata in [Some(layout), Some(json!({"kind":"invalid"})), None] {
        let mut disk = disk.clone();
        let state = &mut disk["state:sp-example"];
        state["tabGroups"] = json!([{"tabIndexes":[0,1],"activeTabIndex":0}]);
        if let Some(layout) = metadata {
            state["tabGroups"][0]["layout"] = layout;
        }
        let mut ws = from_json(disk);
        boot_workspace(&mut ws, BootOptions::default()).unwrap();
        let view = ws.space_view("sp-example").unwrap();
        assert_eq!(view.tabs.len(), 2);
        assert!(view.tab_groups[0].layout.is_none());
        assert!(!view.tabs[0].cold);
        assert!(view.tabs[1].cold);
        let saved = disk_value(&ws);
        assert_eq!(saved["state:sp-example"]["tabs"], json!([tree, tree]));
        assert_eq!(disk_value(&from_json(saved.clone())), saved);
    }
}

#[test]
fn oversized_terminal_tree_keeps_every_leaf_without_exceeding_the_card_limit() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    let state = &mut disk["state:sp-example"];
    let leaves: Vec<_> = (0..5)
        .map(|i| json!({"kind":"leaf","cwd":format!("/repo/{i}"),"active":i==3}))
        .collect();
    state["tabs"][0]["tree"]["children"] = json!(leaves);
    state["tabGroups"] = json!([{"tabIndexes":[0],"activeTabIndex":0,"layout":{"kind":"card","tabIndexes":[0],"activeTabIndex":0}}]);
    let mut ws = from_json(disk);
    boot_workspace(&mut ws, BootOptions::default()).unwrap();
    let view = ws.space_view("sp-example").unwrap();
    assert_eq!(view.tabs.len(), 5);
    assert!(view.tab_groups[0].layout.is_none());
    assert_eq!(view.active_tab_id, Some(view.tabs[3].id));
    assert_eq!(view.tabs.iter().filter(|tab| !tab.cold).count(), 1);
    for (i, tab) in view.tabs.iter().enumerate() {
        assert_eq!(terminal(tab).cwd, Some(format!("/repo/{i}")));
        assert_eq!(terminal(tab).tree.leaf_ids().len(), 1);
    }
    let saved = disk_value(&ws);
    assert_eq!(disk_value(&from_json(saved.clone())), saved);
}

#[test]
fn standalone_agent_tree_survives_a_broken_sibling_and_keeps_its_single_card_marker() {
    let mut disk: Value = serde_json::from_slice(MAIN).unwrap();
    let state = &mut disk["state:sp-example"];
    state["tabs"].as_array_mut().unwrap().push(Value::Null);
    state["tabGroups"] = json!([{"tabIndexes":[0,1],"activeTabIndex":0,"layout":{"kind":"card","tabIndexes":[0,1],"activeTabIndex":0}}]);
    let saved = disk_value(&from_json(disk));
    let state = &saved["state:sp-example"];
    assert_eq!(
        state["tabGroups"][0]["layout"],
        json!({"kind":"card","tabIndexes":[0],"activeTabIndex":0})
    );
    let restored = from_json(saved.clone());
    let view = restored.space_view("sp-example").unwrap();
    assert!(view.tab_groups.is_empty());
    assert_eq!(view.tabs.len(), 1);
    assert_eq!(terminal(&view.tabs[0]).tree.leaf_ids().len(), 3);
    assert_eq!(disk_value(&restored), saved);
}

const SESSION: &str = "claude:01a282fb-034e-7d33-a2e1-2f67e48f5bea";

fn two_panes() -> (Workspace, TabId, u32, u32) {
    let mut ws = Workspace::new();
    boot_workspace(&mut ws, launch("/project")).unwrap();
    let tab = ws.spaces[0].tabs[0].id;
    let left = terminal(&ws.spaces[0].tabs[0]).active_leaf_id;
    ws.apply_pane(
        tab,
        PaneAction::Split {
            direction: SplitDir::Row,
        },
    )
    .unwrap();
    let right = terminal(&ws.spaces[0].tabs[0]).active_leaf_id;
    (ws, tab, left, right)
}

#[test]
fn the_exact_session_of_each_pane_comes_back_and_only_there() {
    let (mut ws, tab, left, right) = two_panes();
    assert!(ws.agent_running(left, Some(SESSION)));
    assert!(!ws.agent_running(left, Some(SESSION)));
    // Nothing to continue while it is open, so the screen hears nothing.
    let view = serde_json::to_string(&ws.space_view(&ws.spaces[0].meta.id).unwrap()).unwrap();
    assert!(!view.contains(SESSION));
    // Moving a pane takes its session along.
    ws.apply_pane(
        tab,
        PaneAction::Swap {
            direction: PaneDirection::Left,
            bounds: None,
        },
    )
    .unwrap();
    assert_eq!(ws.pane_agent(left).unwrap().key, SESSION);
    assert!(ws.pane_agent(right).is_none());

    let mut back = load_workspace(&save_workspace(&ws).unwrap()).unwrap();
    let leaves = terminal(&back.spaces[0].tabs[0]).tree.leaf_ids();
    let ended: Vec<_> = leaves
        .iter()
        .filter_map(|leaf| back.pane_agent(*leaf).map(|a| (*leaf, a.clone())))
        .collect();
    let [(leaf, agent)] = &ended[..] else {
        panic!("one pane had an agent")
    };
    assert!(agent.key == SESSION && !agent.here && !agent.wanted);
    // A second crash before anyone continued it loses nothing.
    assert_eq!(disk_value(&back), disk_value(&ws));
    // The new shell in that pane says that no agent runs. It stays on offer.
    assert!(!back.agent_running(*leaf, None));
    assert!(back.want_pane_agent("claude:other").is_none());
    assert_eq!(back.want_pane_agent(SESSION).unwrap().1, *leaf);
    assert!(back.take_wanted(*leaf) && !back.take_wanted(*leaf));
    assert!(back.agent_running(*leaf, Some(SESSION)));
    assert!(back.want_pane_agent(SESSION).is_none());
    assert!(!back.forget_pane_agent(*leaf));
    // The person leaves the agent, so there is nothing to come back to.
    assert!(back.agent_running(*leaf, None));
    assert!(back.pane_agent(*leaf).is_none());
}

#[test]
fn a_saved_session_that_is_not_exact_is_dropped_and_the_pane_stays() {
    let (mut ws, _, left, _) = two_panes();
    ws.agent_running(left, Some(SESSION));
    let disk = disk_value(&ws).to_string();
    assert_eq!(disk.matches(SESSION).count(), 1);
    for bad in ["claude:$(rm)", "other:1", "claude:", "claude"] {
        let back = load_workspace(disk.replace(SESSION, bad).as_bytes()).unwrap();
        let leaves = terminal(&back.spaces[0].tabs[0]).tree.leaf_ids();
        assert_eq!(leaves.len(), 2);
        assert!(leaves.iter().all(|leaf| back.pane_agent(*leaf).is_none()));
    }
    ws.agent_interrupted(left);
    assert!(ws.forget_pane_agent(left) && ws.pane_agent(left).is_none());
}
