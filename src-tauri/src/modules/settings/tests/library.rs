use super::*;

#[test]
fn snippet_edits_preserve_other_items_and_reject_duplicate_handles() {
    let mut existing = vec![
        json!({"id": "a", "handle": "review"}),
        json!({"id": "b", "handle": "notes"}),
    ];
    let mut snippet = PromptSnippet {
        id: "b".into(),
        handle: "review".into(),
        name: "Review".into(),
        description: String::new(),
        content: "Review these changes".into(),
    };
    assert!(validate_snippet(&snippet, &existing).is_err());
    snippet.handle = "review-2".into();
    validate_snippet(&snippet, &existing).unwrap();
    upsert(&mut existing, &snippet.id, json!(snippet));
    assert_eq!(existing.len(), 2);
    assert_eq!(existing[0]["handle"], "review");
    assert_eq!(existing[1]["handle"], "review-2");
}

#[test]
fn settings_edits_publish_and_update_the_existing_legacy_library() {
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use tauri::utils::config::AppDirectoriesOverride;

    let directory = tempfile::tempdir().unwrap();
    let mut context = mock_context(noop_assets());
    context.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(directory.path().into()));
    let app = mock_builder()
        .plugin(crate::modules::legacy_store::LegacyStore::default())
        .manage(StateStream::default())
        .build(context)
        .unwrap();
    let app = app.handle();
    let store = app.store(PROFILE_FILE).unwrap();
    store.set("activeAgentId", "a-old");
    store.set("customAgents", json!([
        {"id":"a-old","name":"Old reviewer","description":"","instructions":"Review","builtIn":false,"icon":"reviewer"},
        {"future":"unrecognized"}
    ]));
    store.set("extra", 17);
    update_library(app, None).unwrap();
    let stream = app.state::<StateStream>();
    let hub = stream.test_hub();
    let snapshot = || {
        hub.open_window("settings");
        hub.set_subscribed("settings", "settings:assistant-library".into(), true)
            .unwrap();
        let result = hub.begin_poll("settings", 0).unwrap().timeout().unwrap();
        let Change::Replace(value) = result.frames.into_iter().next().unwrap().change else {
            panic!("expected snapshot")
        };
        value
    };
    assert_eq!(snapshot()["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot()["activeId"], "a-old");
    update_library(
        app,
        Some(AssistantLibraryEdit::DeleteProfile("a-old".into())),
    )
    .unwrap();
    assert_eq!(snapshot()["activeId"], DEFAULT_PROFILE);
    assert_eq!(store.get("activeAgentId").unwrap(), DEFAULT_PROFILE);
    assert_eq!(
        store.get("customAgents").unwrap(),
        json!([{"future":"unrecognized"}])
    );
    assert_eq!(store.get("extra").unwrap(), 17);
}
