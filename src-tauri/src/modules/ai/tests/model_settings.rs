use super::model_preferences;
use serde_json::json;
use terax_ai::wire::resolve_model;
use terax_state::settings_store::SettingsStore;

#[test]
fn model_preparation_uses_live_preferences_and_explicit_selection() {
    let directory = tempfile::tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let (model, _, instructions) = model_preferences(&store, None).unwrap();
    assert_eq!(model, terax_ai::wire::DEFAULT_MODEL_ID);
    assert!(instructions.is_empty());

    let patch = json!({
        "defaultModelId": "lmstudio-local",
        "lmstudioBaseURL": "http://127.0.0.1:2345/v1",
        "lmstudioModelId": "studio-model",
        "customInstructions": "Prefer concise answers.",
        "customEndpoints": [{
            "id": "team",
            "name": "Team",
            "baseURL": "https://models.example.test/v1",
            "modelId": "team-model",
            "contextLimit": 64000
        }]
    });
    store.update(patch.as_object().unwrap().clone()).unwrap();

    let (model, settings, instructions) = model_preferences(&store, None).unwrap();
    assert_eq!(model, "lmstudio-local");
    assert_eq!(instructions, "Prefer concise answers.");
    assert_eq!(
        settings.lmstudio_base_url.as_deref(),
        Some("http://127.0.0.1:2345/v1")
    );
    assert_eq!(
        resolve_model(&model, &settings).unwrap().model_id,
        "studio-model"
    );

    let (model, settings, _) = model_preferences(&store, Some("compat-team".into())).unwrap();
    assert_eq!(model, "compat-team");
    let target = resolve_model(&model, &settings).unwrap();
    assert_eq!(target.model_id, "team-model");
    assert_eq!(target.context_limit, 64_000);
    assert_eq!(
        settings.custom_endpoints[0].base_url,
        "https://models.example.test/v1"
    );
}
