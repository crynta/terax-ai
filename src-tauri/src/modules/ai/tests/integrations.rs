use super::*;

#[test]
fn staged_paths_include_rename_sources_in_the_secret_policy() {
    assert!(check_paths("/repo", "src/index.ts", None).is_ok());
    assert!(check_paths("/repo", "src/index.ts", Some(".env")).is_err());
    assert!(check_paths("/repo", "keys/id_rsa", None).is_err());
}

#[test]
fn commit_subject_repairs_format_without_accepting_incomplete_lines() {
    assert_eq!(
        commit_subject("\n```text\n'fix(editor): preserve selection'\n```\n"),
        "fix(editor): preserve selection"
    );
    assert!(valid_subject("docs: update instructions"));
    assert!(!valid_subject("fix(editor):"));
    assert!(!valid_subject("update selection"));
    assert_eq!(without_fences("```ts\n  value\n```"), "  value");
}

#[test]
fn completion_uses_its_own_provider_and_model() {
    let settings = wire::ModelSettings::default();
    let (provider, model) = completion_model(AutocompleteProvider::Groq, "", &settings);
    let target = wire::resolve_completion_model(provider, model, &settings).unwrap();
    assert_eq!(target.provider, "groq");
    assert_eq!(target.model_id, "openai/gpt-oss-20b");
    assert_ne!(
        inline_key("one", "id").unwrap(),
        inline_key("two", "id").unwrap()
    );
    assert!(inline_key("one", "bad:id").is_err());
}

#[test]
fn local_completion_prefers_the_override_then_the_configured_server_model() {
    let settings = wire::ModelSettings {
        lmstudio_model_id: Some(" loaded-model ".into()),
        mlx_model_id: Some("mlx-model".into()),
        ollama_model_id: Some("ollama-model".into()),
        ..Default::default()
    };
    for (provider, configured) in [
        (AutocompleteProvider::Lmstudio, "loaded-model"),
        (AutocompleteProvider::Mlx, "mlx-model"),
        (AutocompleteProvider::Ollama, "ollama-model"),
    ] {
        for (requested, expected) in [("", configured), ("  ", configured), (" custom ", "custom")]
        {
            let (id, model) = completion_model(provider, requested, &settings);
            let target = wire::resolve_completion_model(id, model, &settings).unwrap();
            assert_eq!(target.model_id, expected, "{id}");
        }
    }

    for configured in [None, Some(String::new()), Some(" ".into())] {
        let settings = wire::ModelSettings {
            lmstudio_model_id: configured,
            ..Default::default()
        };
        let (id, model) = completion_model(AutocompleteProvider::Lmstudio, "", &settings);
        let target = wire::resolve_completion_model(id, model, &settings).unwrap();
        assert_eq!(target.model_id, "qwen2.5-coder-7b-instruct");
    }
}

#[test]
fn google_completion_uses_flash_lite_only_when_no_model_is_selected() {
    let settings = wire::ModelSettings::default();
    assert_eq!(
        completion_model(AutocompleteProvider::Google, " ", &settings),
        ("google", "gemini-3.5-flash-lite")
    );
    assert_eq!(
        completion_model(AutocompleteProvider::Google, "gemini-4-neon", &settings),
        ("google", "gemini-4-neon")
    );
}

#[test]
fn cancellation_applies_before_or_after_inline_admission() {
    let runtime = RuntimeState::default();
    let key = inline_key("first", "request").unwrap();
    runtime.cancel_inline("first", &key);
    assert!(runtime.reserve_inline("first", &key).unwrap().is_none());
    let other = inline_key("second", "request").unwrap();
    let lease = runtime.reserve_inline("second", &other).unwrap().unwrap();
    assert!(!*lease.control.cancellation().borrow());
    runtime.cancel_inline("second", &other);
    assert!(*lease.control.cancellation().borrow());
}
