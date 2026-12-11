use std::sync::Arc;

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindowBuilder};
use terax_state::settings_store::{SettingsStore, SETTINGS_TOPIC};
use terax_state::{Change, StateHub};

#[test]
fn theme_patches_publish_and_persist_through_native_ipc() {
    let directory = tempfile::tempdir().unwrap();
    let hub = Arc::new(StateHub::default());
    let publish_hub = Arc::clone(&hub);
    let store = SettingsStore::load(directory.path(), move |topic, change| {
        publish_hub.publish(topic, change);
    })
    .unwrap();
    let app = mock_builder()
        .manage(store)
        .invoke_handler(tauri::generate_handler![super::settings_update])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "settings", Default::default())
        .build()
        .unwrap();

    hub.open_window("main");
    hub.set_subscribed("main", SETTINGS_TOPIC.into(), true)
        .unwrap();
    let before = hub.begin_poll("main", 0).unwrap().timeout().unwrap();

    let patches = [json!({"theme": "dark"}), json!({"themeId": "custom-night"})];
    for (index, patch) in patches.into_iter().enumerate() {
        let request = InvokeRequest {
            cmd: "settings_update".into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body: InvokeBody::Json(json!({"patch": patch})),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        };
        let revision = get_ipc_response(&window, request)
            .unwrap()
            .deserialize::<u64>()
            .unwrap();
        assert_eq!(revision, index as u64 + 1);
    }
    let Change::Replace(previous) = &before.frames[0].change else {
        panic!("expected initial settings snapshot")
    };
    assert_eq!(previous["revision"], 0);
    let response = hub
        .begin_poll("main", before.rev)
        .unwrap()
        .timeout()
        .unwrap();
    assert_eq!(response.frames.len(), 1);
    let Change::Replace(snapshot) = &response.frames[0].change else {
        panic!("expected settings snapshot")
    };
    assert_eq!(snapshot["revision"], 2);
    assert_eq!(snapshot["theme"], "dark");
    assert_eq!(snapshot["themeId"], "custom-night");

    app.state::<SettingsStore>().flush().unwrap();
    let saved: Value = serde_json::from_slice(
        &std::fs::read(directory.path().join("terax-settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["theme"], "dark");
    assert_eq!(saved["themeId"], "custom-night");
    assert!(saved.get("revision").is_none());
}
