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

#[test]
fn bedrock_resolves_the_saved_endpoint_for_both_chat_and_completion() {
    use terax_ai::wire::{encode, resolve_completion_model, StepRequest};
    use terax_state::settings::EndpointEdit;
    let directory = tempfile::tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let generic = "https://example.test/v1";
    store
        .update(
            json!({"openaiCompatibleBaseURL":generic})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
    let edit = |action| store.edit_endpoint("work".into(), action, true).unwrap();
    edit(EndpointEdit::AddBedrock);
    edit(EndpointEdit::ModelId("test-model".into()));
    let settings = || model_preferences(&store, None).unwrap().1;
    let id = "compat-work";
    let completion = |id| resolve_completion_model("openai-compatible", id, &settings());
    assert!(completion(id).is_err());
    edit(EndpointEdit::AwsProfile("team".into()));
    edit(EndpointEdit::AwsRegion("us-west-2".into()));
    for target in [
        resolve_model(id, &settings()).unwrap(),
        completion(id).unwrap(),
    ] {
        assert!(target.keyring_account.is_none());
        let request = encode(
            &target,
            Some("stale-key"),
            &StepRequest {
                stable_system: "test",
                plan_system: None,
                messages: &[],
                tools: &[],
                previous_response_id: None,
                temperature: None,
            },
        )
        .unwrap();
        assert_eq!(
            request.url,
            "https://bedrock-runtime.us-west-2.amazonaws.com/openai/v1/chat/completions"
        );
        assert_eq!(request.bedrock.unwrap().profile, "team");
        assert_eq!(request.body["model"], "test-model");
        assert!(!request.headers.contains_key("authorization"));
        assert!(!request.allow_private);
    }
    edit(EndpointEdit::Remove);
    assert!(completion(id).is_err());
    assert_eq!(completion("regular").unwrap().model_id, "regular");
    edit(EndpointEdit::Add);
    edit(EndpointEdit::BaseUrl(generic.into()));
    edit(EndpointEdit::ModelId("custom".into()));
    assert_eq!(
        completion(id).unwrap().keyring_account.as_deref(),
        Some("compat-work-api-key")
    );
}

#[test]
fn retry_preserves_completed_tools_and_never_replays_an_unknown_result() {
    use super::prepare_retry;
    use terax_ai::history::Conversation;
    let user = json!({"id":"user", "role":"user", "parts":[{"type":"text","text":"inspect"}], "teraxTurnError":"connection lost"});
    let tool = json!({"role":"assistant", "id":"call", "parts":[{"type":"tool-edit_file","state":"output-available","output":{"ok":true}}]});
    let partial = json!({"role":"assistant","parts":[{"type":"text","text":"part"}],"metadata":{"error":"connection lost"}});
    let mut conversation = Conversation::new(vec![user.clone(), tool.clone(), partial]);
    assert!(prepare_retry(&mut conversation, "older-user").is_err());
    prepare_retry(&mut conversation, "user").unwrap();
    assert_eq!(conversation.messages.len(), 2);
    assert_eq!(conversation.messages[1], tool);
    assert!(conversation.messages[0].get("teraxTurnError").is_none());
    assert!(prepare_retry(&mut conversation, "user").is_err());

    let mut pending = Conversation::new(vec![
        user,
        json!({"role":"assistant","parts":[{"type":"tool-edit_file","state":"output-error"}]}),
    ]);
    let original = pending.clone();
    assert!(prepare_retry(&mut pending, "user").is_err());
    assert_eq!(pending, original);
}
