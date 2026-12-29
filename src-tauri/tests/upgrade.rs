//! Synthetic profile in the format shared by v1.0.1 and v1.0.2.
//! Keep these files independent of the current writers. Refresh them from
//! the last release when a stored format changes.

use std::{fs, path::Path};

use serde_json::{json, Map, Value};
use terax_ai::history::{derive_title, validate_versioned, Conversation};
use terax_lib::modules::ai_sessions::SessionMeta;
use terax_state::settings::Welcome;
use terax_state::settings_store::SettingsStore;
use terax_state::workspace::persistence::{
    boot_workspace, load_workspace, save_workspace, BootOptions,
};
use terax_state::workspace::{TabKind, WorkspaceCommand, WorkspaceEnv};

#[test]
fn upgrade_from_1_0_2_preserves_settings_tabs_and_chats_after_the_first_save() {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.0.2");
    let profile = tempfile::tempdir().unwrap();
    let settings = "terax-settings.json";
    fs::copy(old.join(settings), profile.path().join(settings)).unwrap();
    let open = || SettingsStore::load(profile.path(), |_, _| {}).unwrap();
    let store = open();
    store
        .update_durable(Map::from_iter([("showHidden".into(), json!(true))]))
        .unwrap();
    drop(store);
    open().read_settings(|s| {
        assert!(s.show_hidden && s.editor_word_wrap);
        assert_eq!(s.terminal_scrollback, 8400);
        assert_eq!(s.theme_id, "nord");
        assert_eq!(s.welcome, Welcome::Seen);
    });

    let boot = |bytes: &[u8]| {
        let mut workspace = load_workspace(bytes).unwrap();
        boot_workspace(&mut workspace, BootOptions::default()).unwrap();
        workspace
    };
    let mut workspace = boot(&fs::read(old.join("terax-spaces.json")).unwrap());
    assert_eq!(workspace.active_id(), Some("default"));
    let local = workspace.space_view("default").unwrap();
    let editor = local.tabs[1].id;
    assert_eq!(local.active_tab_id, Some(editor));

    // Switching spaces before the first save used to leave the editor selected by its old index.
    workspace
        .apply(
            WorkspaceCommand::ReorderTabByGap {
                tab_id: editor,
                gap: 0,
            },
            0.0,
        )
        .unwrap();
    workspace
        .apply(
            WorkspaceCommand::SwitchSpace {
                space_id: "sp-1".into(),
            },
            0.0,
        )
        .unwrap();
    let reopened = boot(&save_workspace(&workspace).unwrap());
    assert_eq!(reopened.active_id(), Some("sp-1"));
    let local = reopened.space_view("default").unwrap();
    assert_eq!(local.tabs.len(), 2);
    assert_eq!(local.active_tab_id, Some(local.tabs[0].id));
    assert_eq!(local.tab_groups[0].active_tab_id, local.tabs[0].id);
    assert!(
        matches!(&local.tabs[0].kind, TabKind::Editor { path, .. } if path == "D:/sample/notes.md")
    );
    assert_eq!(local.tabs[1].title, "Tests");
    let remote = &reopened.spaces()[1];
    assert!(matches!(&remote.meta.env, WorkspaceEnv::Wsl { distro } if distro == "Ubuntu"));
    assert!(
        matches!(&remote.tabs[0].kind, TabKind::Terminal(t) if t.blocks && t.cwd.as_deref() == Some("/sample/src"))
    );

    let index: Value =
        serde_json::from_slice(&fs::read(old.join("terax-ai-sessions.json")).unwrap()).unwrap();
    let sessions: Vec<SessionMeta> = serde_json::from_value(index["sessions"].clone()).unwrap();
    let saved = serde_json::to_value(sessions).unwrap();
    assert_eq!(saved, index["sessions"]);
    assert_eq!(saved[1]["id"], index["activeId"]);
    for session in saved.as_array().unwrap() {
        let id = session["id"].as_str().unwrap();
        let bytes = fs::read(old.join(format!("conversations/session-{id}.json"))).unwrap();
        validate_versioned(&bytes).unwrap();
        let original: Value = serde_json::from_slice(&bytes).unwrap();
        let (chat, _) = Conversation::decode(&bytes).unwrap();
        let (reopened, _) = Conversation::decode(&chat.encode().unwrap()).unwrap();
        assert_eq!(
            derive_title(&reopened.messages),
            session["title"].as_str().unwrap()
        );
        assert_eq!(json!(reopened.messages), original["messages"]);
    }
}
