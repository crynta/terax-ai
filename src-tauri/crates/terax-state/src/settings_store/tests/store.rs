use std::sync::Barrier;

use serde_json::json;
use tempfile::tempdir;

use super::*;

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn snapshot(hub: &StateHub, topic: &str) -> Value {
    hub.open_window("settings-test");
    hub.set_subscribed("settings-test", topic.into(), true)
        .unwrap();
    let response = hub
        .begin_poll("settings-test", 0)
        .unwrap()
        .timeout()
        .unwrap();
    let Change::Replace(value) = response.frames.into_iter().next().unwrap().change else {
        panic!("expected replacement");
    };
    value
}

fn patch(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn example_theme(id: &str) -> Theme {
    validate_theme(&json!({"id": id, "name": "Example", "variants":{"dark":{}}})).unwrap()
}

#[test]
fn publishes_both_topics_and_persists_flat_documents_preserving_unknown_data() {
    let directory = tempdir().unwrap();
    let settings_file = directory.path().join(SETTINGS_FILE);
    let themes_file = directory.path().join(THEMES_FILE);
    fs::write(
        &settings_file,
        br#"{"showHiddenDirectories":true,"future":9}"#,
    )
    .unwrap();
    fs::write(
        &themes_file,
        br#"{"other":23,"themes":[{"id":"older","name":"Older","variants":{"dark":{}},"future":"keep"}]}"#,
    )
    .unwrap();
    let hub = Arc::new(StateHub::default());
    let store = SettingsStore::load(directory.path(), hub.clone()).unwrap();
    assert_eq!(snapshot(&hub, SETTINGS_TOPIC)["showHidden"], true);
    assert_eq!(snapshot(&hub, CUSTOM_THEMES_TOPIC)[0]["id"], "older");

    store.save_theme(example_theme("newer")).unwrap();
    store.update(patch(json!({"editorFontSize": 16}))).unwrap();
    assert_eq!(snapshot(&hub, CUSTOM_THEMES_TOPIC)[1]["id"], "newer");
    assert_eq!(snapshot(&hub, SETTINGS_TOPIC)["editorFontSize"], 16.0);
    store.flush().unwrap();

    let settings = read_json(&settings_file);
    assert!(settings["schemaVersion"].is_number());
    assert_eq!(settings["showHidden"], true);
    assert_eq!(settings["editorFontSize"], 16.0);
    assert_eq!(settings["future"], 9);
    let themes = read_json(&themes_file);
    assert_eq!(themes["other"], 23);
    assert_eq!(themes["themes"][0]["future"], "keep");
    assert_eq!(themes["themes"][1]["id"], "newer");
}

#[test]
fn a_malformed_settings_file_leaves_themes_usable_and_the_bad_file_intact() {
    let directory = tempdir().unwrap();
    let path = directory.path().join(SETTINGS_FILE);
    let corrupt = b"{broken";
    fs::write(&path, corrupt).unwrap();
    let hub = Arc::new(StateHub::default());
    let store = SettingsStore::load(directory.path(), hub.clone()).unwrap();
    assert_eq!(snapshot(&hub, SETTINGS_TOPIC)["showHidden"], false);
    assert!(store.update(patch(json!({"showHidden":true}))).is_err());
    assert!(store.reset(&["showHidden".into()]).is_err());
    store.save_theme(example_theme("valid")).unwrap();
    drop(store);
    assert_eq!(fs::read(path).unwrap(), corrupt);
    assert_eq!(
        read_json(&directory.path().join(THEMES_FILE))["themes"][0]["id"],
        "valid"
    );
}

#[test]
fn a_malformed_theme_file_leaves_settings_usable_and_the_bad_file_intact() {
    let directory = tempdir().unwrap();
    let path = directory.path().join(THEMES_FILE);
    fs::write(&path, "null").unwrap();
    let hub = Arc::new(StateHub::default());
    let store = SettingsStore::load(directory.path(), hub.clone()).unwrap();
    assert_eq!(snapshot(&hub, CUSTOM_THEMES_TOPIC), json!([]));
    assert!(store.save_theme(example_theme("valid")).is_err());
    assert!(store.delete_theme("missing").is_err());
    store.update(patch(json!({"showHidden":true}))).unwrap();
    store.flush().unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "null");
    assert_eq!(
        read_json(&directory.path().join(SETTINGS_FILE))["showHidden"],
        true
    );
}

#[test]
fn concurrent_mutations_are_reflected_in_the_hub_and_on_disk() {
    let directory = tempdir().unwrap();
    let hub = Arc::new(StateHub::default());
    let store = SettingsStore::load(directory.path(), hub.clone()).unwrap();
    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            store.update(patch(json!({"showHidden":true}))).unwrap();
            store
                .set_lsp_activation("rust".into(), Some(LspActivation::Enabled))
                .unwrap();
        });
        scope.spawn(|| {
            barrier.wait();
            store.update(patch(json!({"editorFontSize":16}))).unwrap();
            store
                .set_lsp_activation("typescript".into(), Some(LspActivation::Dismissed))
                .unwrap();
        });
    });
    let value = snapshot(&hub, SETTINGS_TOPIC);
    assert_eq!(value["showHidden"], true);
    assert_eq!(value["editorFontSize"], 16.0);
    assert_eq!(
        value["lspActivation"],
        json!({"rust": "enabled", "typescript": "dismissed"})
    );
    drop(store);
    assert_eq!(read_json(&directory.path().join(SETTINGS_FILE)), value);
}

#[test]
fn writes_are_debounced_per_document_and_flush_bypasses_both_deadlines() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), Arc::default()).unwrap();
    let settings_path = directory.path().join(SETTINGS_FILE);
    let themes_path = directory.path().join(THEMES_FILE);
    let writer = store.shared.writer.lock().unwrap();
    store.update(patch(json!({"editorFontSize":16}))).unwrap();
    let first_deadline = store.shared.lock().settings_due.unwrap();
    store.update(patch(json!({"editorFontSize":17}))).unwrap();
    store.save_theme(example_theme("example")).unwrap();

    {
        let mut state = store.shared.lock();
        assert!(state.settings_due.unwrap() >= first_deadline);
        // Move the deadlines well into the future to exercise the scheduler
        // without a wall-clock race against the worker.
        let deadline = Instant::now() + Duration::from_secs(10);
        state.settings_due = Some(deadline);
        state.themes_due = Some(deadline);
    }
    drop(writer);
    store.shared.write_pending(false).unwrap();
    assert!(!settings_path.exists());
    assert!(!themes_path.exists());
    {
        store.shared.lock().settings_due = Some(Instant::now());
    }
    store.shared.write_pending(false).unwrap();
    assert_eq!(read_json(&settings_path)["editorFontSize"], 17.0);
    assert!(!themes_path.exists());
    store.flush().unwrap();
    assert_eq!(read_json(&themes_path)["themes"][0]["id"], "example");
}

#[test]
fn failed_atomic_replacement_keeps_the_document_dirty_for_retry() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), Arc::default()).unwrap();
    let path = directory.path().join(SETTINGS_FILE);
    fs::create_dir(&path).unwrap();
    let existing = path.join("existing");
    fs::write(&existing, "preserved").unwrap();

    store.update(patch(json!({"showHidden":true}))).unwrap();
    assert!(store.flush().is_err());
    assert_eq!(fs::read_to_string(&existing).unwrap(), "preserved");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);

    fs::remove_dir_all(&path).unwrap();
    store.flush().unwrap();
    assert_eq!(read_json(&path)["showHidden"], true);
}

#[test]
fn worker_persists_existing_store_migration_without_a_mutation() {
    let directory = tempdir().unwrap();
    let path = directory.path().join(SETTINGS_FILE);
    fs::write(&path, br#"{"showHiddenDirectories":true}"#).unwrap();
    let _store = SettingsStore::load(directory.path(), Arc::default()).unwrap();

    let limit = Instant::now() + Duration::from_secs(5);
    loop {
        let state = read_json(&path);
        if state["schemaVersion"] == SCHEMA_VERSION {
            assert_eq!(state["showHidden"], true);
            break;
        }
        assert!(Instant::now() < limit, "settings migration did not persist");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn both_subscribed_windows_receive_the_latest_replacements() {
    let directory = tempdir().unwrap();
    let hub = Arc::new(StateHub::default());
    let store = SettingsStore::load(directory.path(), hub.clone()).unwrap();
    let windows = ["main", "settings"].map(|label| {
        hub.open_window(label);
        for topic in [SETTINGS_TOPIC, CUSTOM_THEMES_TOPIC] {
            hub.set_subscribed(label, topic.into(), true).unwrap();
        }
        let first = hub.begin_poll(label, 0).unwrap().timeout().unwrap();
        assert!(first.snapshot);
        assert_eq!(first.frames.len(), 2);
        (label, first.rev)
    });
    store.update(patch(json!({"showHidden":true}))).unwrap();
    store.update(patch(json!({"editorFontSize":18}))).unwrap();
    store.save_theme(example_theme("new-theme")).unwrap();

    for (label, rev) in windows {
        let update = hub.begin_poll(label, rev).unwrap().timeout().unwrap();
        assert!(!update.snapshot);
        assert_eq!(update.frames.len(), 2);
        assert_eq!(update.frames[0].topic, SETTINGS_TOPIC);
        let Change::Replace(settings) = &update.frames[0].change else {
            panic!("expected settings replacement")
        };
        assert_eq!(settings["showHidden"], true);
        assert_eq!(settings["editorFontSize"], 18);
        assert_eq!(update.frames[1].topic, CUSTOM_THEMES_TOPIC);
        let Change::Replace(themes) = &update.frames[1].change else {
            panic!("expected themes replacement")
        };
        assert_eq!(themes[0]["id"], "new-theme");
    }
}
