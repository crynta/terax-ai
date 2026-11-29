use super::*;

#[test]
fn only_the_remaining_legacy_documents_can_be_opened_by_the_plugin() {
    for (path, allowed) in [
        ("terax-spaces.json", true),
        ("terax-ai-agents.json", true),
        ("terax-ai-snippets.json", true),
        ("terax-ai-sessions.json", true),
        ("terax-ai-todos.json", true),
        ("terax-settings.json", false),
        ("terax-custom-themes.json", false),
        ("./terax-settings.json", false),
        ("../terax-ai-agents.json", false),
    ] {
        let args = InvokeBody::Json(serde_json::json!({ "path": path }));
        assert_eq!(allowed_path(&args), allowed, "{path}");
    }
    assert!(!allowed_path(&InvokeBody::Raw(vec![])));
}
