use std::sync::Barrier;

use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::settings::Welcome;
use crate::StateHub;

fn load_store(directory: &Path, hub: &Arc<StateHub>) -> SettingsStore {
    let hub = Arc::clone(hub);
    SettingsStore::load(directory, move |topic, change| hub.publish(topic, change)).unwrap()
}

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
    let store = load_store(directory.path(), &hub);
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
    let store = load_store(directory.path(), &hub);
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
    let store = load_store(directory.path(), &hub);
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
    let store = load_store(directory.path(), &hub);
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
    let mut value = snapshot(&hub, SETTINGS_TOPIC);
    let revision = value.as_object_mut().unwrap().remove("revision");
    assert_eq!(revision, Some(json!(4)));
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
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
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
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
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
    let _store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();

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
    let store = load_store(directory.path(), &hub);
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

#[test]
fn durable_saves_report_disk_errors_and_leave_each_document_retryable() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let settings = directory.path().join(SETTINGS_FILE);
    let themes = directory.path().join(THEMES_FILE);
    fs::create_dir(&settings).unwrap();
    fs::create_dir(&themes).unwrap();

    let errors = store
        .update_durable(patch(json!({"showHidden":true})))
        .unwrap_err();
    assert!(errors["store"].contains(SETTINGS_FILE));
    let error = store
        .save_theme_durable(example_theme("imported"))
        .unwrap_err();
    assert!(error.contains(THEMES_FILE));

    fs::remove_dir(&settings).unwrap();
    fs::remove_dir(&themes).unwrap();
    store.flush().unwrap();
    assert_eq!(read_json(&settings)["showHidden"], true);
    assert_eq!(read_json(&themes)["themes"][0]["id"], "imported");
}

#[test]
fn durable_saves_acknowledge_only_the_requested_document() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let settings = directory.path().join(SETTINGS_FILE);
    let themes = directory.path().join(THEMES_FILE);
    fs::create_dir(&settings).unwrap();
    store.update(patch(json!({"editorFontSize":16}))).unwrap();

    store.save_theme_durable(example_theme("imported")).unwrap();
    assert_eq!(read_json(&themes)["themes"][0]["id"], "imported");
    fs::remove_dir(&settings).unwrap();
    store
        .update_durable(patch(json!({"showHidden":true})))
        .unwrap();
    assert_eq!(read_json(&settings)["showHidden"], true);
    assert_eq!(read_json(&settings)["editorFontSize"], 16.0);
}

#[test]
fn a_failed_snapshot_preserves_a_newer_pending_edit() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let path = directory.path().join(SETTINGS_FILE);
    fs::create_dir(&path).unwrap();
    let writer = store.shared.lock_writer();
    store.update(patch(json!({"editorFontSize":16}))).unwrap();
    let snapshot = {
        let mut state = store.shared.lock();
        state.settings_due = None;
        Document::Settings.snapshot(&state)
    };
    thread::scope(|scope| {
        scope.spawn(|| {
            store.update(patch(json!({"editorFontSize":17}))).unwrap();
        });
    });
    let deadline = store.shared.lock().settings_due;
    assert!(deadline.is_some());
    assert!(store
        .shared
        .write_snapshot(Document::Settings, &snapshot)
        .is_err());
    assert_eq!(store.shared.lock().settings_due, deadline);
    drop(writer);

    fs::remove_dir(&path).unwrap();
    store.flush().unwrap();
    assert_eq!(read_json(&path)["editorFontSize"], 17.0);
}

#[test]
fn close_rejects_edits_even_while_waiting_for_the_writer() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    store.update(patch(json!({"editorFontSize":16}))).unwrap();
    store.save_theme(example_theme("before-close")).unwrap();
    let writer = store.shared.lock_writer();
    thread::scope(|scope| {
        let closing = scope.spawn(|| store.close());
        let limit = Instant::now() + Duration::from_secs(5);
        while !store.shared.lock().stopping && Instant::now() < limit {
            thread::yield_now();
        }
        let stopping = store.shared.lock().stopping;
        let result = store.update(patch(json!({"editorFontSize":17})));
        let reset = store.reset(&["editorFontSize".into()]);
        let theme = store.delete_theme("before-close");
        drop(writer);
        closing.join().unwrap().unwrap();
        assert!(stopping, "close did not mark the store as stopping");
        assert!(result.is_err());
        assert!(reset.is_err());
        assert!(theme.is_err());
    });

    assert_eq!(
        read_json(&directory.path().join(SETTINGS_FILE))["editorFontSize"],
        16.0
    );
    assert_eq!(
        read_json(&directory.path().join(THEMES_FILE))["themes"][0]["id"],
        "before-close"
    );
}

#[test]
fn a_one_shot_theme_lookup_reads_the_latest_reducer_value() {
    let directory = tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let mut theme = example_theme("new-theme");
    assert_eq!(store.custom_theme(&theme.id), None);
    store.save_theme(theme.clone()).unwrap();
    assert_eq!(store.custom_theme(&theme.id), Some(theme.clone()));
    theme.name = "Updated".into();
    store.save_theme(theme.clone()).unwrap();
    assert_eq!(store.custom_theme(&theme.id), Some(theme));
}

#[test]
fn separate_endpoint_edits_compose_and_cannot_revive_a_removed_endpoint() {
    use crate::settings::EndpointEdit;
    let directory = tempfile::tempdir().unwrap();
    let store = load_store(directory.path(), &Arc::new(StateHub::default()));
    let edit = |action| store.edit_endpoint("one".into(), action, false);
    edit(EndpointEdit::Add).unwrap();
    edit(EndpointEdit::Name("Local".into())).unwrap();
    edit(EndpointEdit::ModelId("model".into())).unwrap();
    assert!(edit(EndpointEdit::ContextLimit(5.0)).is_err());
    store.read_settings(|s| {
        assert_eq!(s.custom_endpoints[0].name, "Local");
        assert_eq!(s.custom_endpoints[0].model_id, "model");
        assert_eq!(s.custom_endpoints[0].context_limit, 128_000.0);
    });
    store
        .update(patch(json!({
            "autocompleteProvider": "openai-compatible",
            "autocompleteModelId": "compat-one",
            "favoriteModelIds": ["compat-one"]
        })))
        .unwrap();
    edit(EndpointEdit::Remove).unwrap();
    store.read_settings(|s| {
        assert!(s.favorite_model_ids.is_empty());
        assert_eq!(
            s.autocomplete_model_id,
            Settings::default().autocomplete_model_id
        );
        assert_eq!(
            s.autocomplete_provider,
            Settings::default().autocomplete_provider
        );
    });
    assert!(edit(EndpointEdit::Name("old draft".into())).is_err());
    assert!(store.read_settings(|s| s.custom_endpoints.is_empty()));
}

#[test]
fn bedrock_requires_explicit_setup_and_is_never_an_implicit_fallback() {
    use crate::settings::{EndpointEdit::*, SettingsPatch};
    let directory = tempdir().unwrap();
    let store = load_store(directory.path(), &Arc::new(StateHub::default()));
    let edit = |id: &str, action| store.edit_endpoint(id.into(), action, true);
    edit("a", Add).unwrap();
    assert!(edit("a", AwsProfile("work".into())).is_err());
    edit("b", AddBedrock).unwrap();
    assert!(edit("b", BaseUrl("https://example.test".into())).is_err());
    edit("b", AwsProfile("work".into())).unwrap();
    edit("b", AwsRegion("us-west-2".into())).unwrap();
    edit("b", ModelId("openai.gpt-oss-20b-1:0".into())).unwrap();
    store
        .update(patch(json!({
            "defaultModelId":"compat-a", "autocompleteProvider":"openai-compatible",
            "autocompleteModelId":"compat-a"
        })))
        .unwrap();
    edit("a", Remove).unwrap();
    let saved = read_json(&directory.path().join(SETTINGS_FILE));
    assert_eq!(
        saved["defaultModelId"],
        Settings::default().default_model_id
    );
    assert_eq!(
        saved["autocompleteModelId"],
        Settings::default().autocomplete_model_id
    );
    assert_eq!(
        saved["customEndpoints"][0]["bedrock"],
        json!({"profile":"work","region":"us-west-2"})
    );
    assert!(serde_json::from_value::<SettingsPatch>(
        json!({"customEndpoints":saved["customEndpoints"]})
    )
    .is_err());
    assert!(serde_json::from_value::<SettingsPatch>(json!({"customEndpoints":[]})).is_ok());
}

#[test]
fn a_new_person_stays_new_until_the_welcome_is_answered() {
    let directory = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
        assert_eq!(store.read_settings(|s| s.welcome), Welcome::New);
        store.close().unwrap();
    }
}

#[test]
fn a_090_user_without_settings_is_known_by_their_tabs() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("terax-spaces.json"), "{}").unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    assert_eq!(store.read_settings(|s| s.welcome), Welcome::Updated);
}

#[test]
fn a_090_user_is_welcomed_once_and_keeps_every_setting() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(SETTINGS_FILE);
    let original = include_bytes!("../../settings/tests/fixtures/v0.9.0.json");
    fs::write(&path, original).unwrap();
    let read =
        || -> Map<String, Value> { serde_json::from_slice(&fs::read(&path).unwrap()).unwrap() };
    let seen = |store: &SettingsStore| store.read_settings(|s| s.welcome == Welcome::Seen);
    let updated = |store: &SettingsStore| store.read_settings(|s| s.welcome == Welcome::Updated);
    let patch = || Map::from_iter([("welcome".to_owned(), json!("seen"))]);

    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    assert!(updated(&store));
    store.close().unwrap();
    drop(store);
    // Closed without an answer: it is asked again.
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    assert!(updated(&store));
    let before = store.read_settings(Clone::clone);
    store.update_durable(patch()).unwrap();
    let mut after = store.read_settings(Clone::clone);
    after.welcome = Welcome::Updated;
    assert_eq!(after, before);
    store.close().unwrap();
    drop(store);

    // 0.9.0 sets single keys of this file and leaves the others alone.
    let mut older = read();
    let known: Map<String, Value> = serde_json::from_slice(original).unwrap();
    for key in known.keys() {
        assert!(older.contains_key(key), "{key}");
    }
    older.insert("theme".into(), "dark".into());
    fs::write(&path, serde_json::to_vec(&older).unwrap()).unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    assert!(seen(&store));
    store.close().unwrap();
}
