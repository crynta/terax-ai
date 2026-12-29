//! Version fixtures model the flat stores from the v0.9.0 and main source key lists.

use super::*;
use serde_json::{json, to_value};

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(value) => value,
        _ => panic!("expected a JSON object"),
    }
}

fn fixture(input: &str) -> Map<String, Value> {
    serde_json::from_str(input).unwrap()
}

#[test]
fn defaults_match_current_webview_preferences() {
    let defaults = Settings::default();
    let expected = fixture(include_str!("fixtures/defaults.json"));
    let mut actual = object(to_value(&defaults).unwrap());
    assert_eq!(actual.remove("schemaVersion"), Some(json!(SCHEMA_VERSION)));
    assert_eq!(actual, expected);
    assert_eq!(Settings::KEYS.len(), 71);
    assert_eq!(actual.len(), Settings::KEYS.len());
    assert_eq!(Settings::from_store(Map::new()), defaults);
}

#[test]
fn legacy_090_store_migrates_without_losing_downgrade_keys() {
    let raw = fixture(include_str!("fixtures/v0.9.0.json"));
    let settings = Settings::from_store(raw.clone());
    assert_eq!(settings.schema_version, SCHEMA_VERSION);
    assert!(settings.show_hidden);
    assert_eq!(settings.background_opacity, 1.0);
    assert_eq!(settings.background_blur, 64);
    assert_eq!(settings.editor_font_size, 8);
    assert_eq!(settings.editor_word_wrap_column, 500);
    assert_eq!(settings.editor_auto_save_delay, 201);
    assert_eq!(settings.terminal_renderer, TerminalRenderer::Webgl);
    assert_eq!(settings.terminal_font_weight, TerminalFontWeight::Semibold);
    assert_eq!(settings.terminal_scrollback, 250);
    assert_eq!(settings.terminal_scroll_speed, 1.0);
    assert_eq!(settings.terminal_mac_option_as_alt, MacOptionAsAlt::Off);
    assert_eq!(settings.autocomplete_model_id, "openai/gpt-oss-20b");
    assert_eq!(settings.favorite_model_ids, ["gpt-5.4-mini"]);
    assert_eq!(settings.recent_model_ids, ["gpt-5.4-mini"]);
    assert_eq!(settings.agent_launch_commands.claude, "claude --continue");
    assert_eq!(settings.agent_launch_commands.codex, "codex");
    assert_eq!(settings.agent_launch_commands.gemini, "gemini");
    assert_eq!(settings.agent_launch_commands.pi, "pi");

    let [endpoint] = settings.custom_endpoints.as_slice() else {
        panic!("expected exactly one migrated endpoint");
    };
    assert_eq!(endpoint.id.len(), 8);
    assert!(endpoint.id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(endpoint.name, "Custom endpoint");
    assert_eq!(endpoint.base_url, "http://127.0.0.1:9000/v1");
    assert_eq!(endpoint.model_id, "legacy-local-coder");
    assert_eq!(endpoint.context_limit, 32000.0);

    let canonical = object(to_value(&settings).unwrap());
    for key in [
        "showHiddenDirectories",
        "openaiCompatibleBaseURL",
        "openaiCompatibleModelId",
        "openaiCompatibleContextLimit",
    ] {
        assert_eq!(canonical.get(key), raw.get(key));
    }
    assert_eq!(Settings::from_store(canonical), settings);
}

#[test]
fn current_store_round_trips_flat_with_unknown_keys() {
    let mut raw = fixture(include_str!("fixtures/main.json"));
    let settings = Settings::from_store(raw.clone());
    assert_eq!(settings.terminal_renderer, TerminalRenderer::Webgpu);
    assert_eq!(settings.autocomplete_model_id, "qwen2.5-coder:7b");
    assert_eq!(settings.shortcuts.len(), 1);
    assert!(settings.window_vibrancy);
    assert!(!settings.show_hidden);
    assert!(!settings.show_external_sessions);
    assert!(!settings.claude_usage_limits);
    assert_eq!(settings.welcome, Welcome::Seen);
    raw.insert("schemaVersion".into(), json!(SCHEMA_VERSION));
    assert_eq!(to_value(&settings).unwrap(), Value::Object(raw));
}

#[test]
fn explicit_hidden_preference_takes_precedence() {
    for (current, expected) in [
        (json!(false), false),
        (json!(true), true),
        (Value::Null, true),
    ] {
        let settings = Settings::from_store(object(json!({
            "showHiddenDirectories": true,
            "showHidden": current,
        })));
        assert_eq!(settings.show_hidden, expected);
    }
}

#[test]
fn compatible_endpoint_migrates_only_when_all_legacy_data_is_present() {
    let populated = json!({
        "customEndpoints": [
            { "id": "current", "name": "", "baseURL": "", "modelId": "", "contextLimit": 128000 }
        ],
        "openaiCompatibleBaseURL": "http://localhost:9000",
        "openaiCompatibleModelId": "legacy"
    });
    let settings = Settings::from_store(object(populated));
    assert_eq!(settings.custom_endpoints[0].id, "current");

    for (url, model) in [
        ("", "legacy"),
        ("http://localhost:9000", "  "),
        (" ", "legacy"),
    ] {
        let settings = Settings::from_store(object(json!({
            "openaiCompatibleBaseURL": url,
            "openaiCompatibleModelId": model,
        })));
        assert!(settings.custom_endpoints.is_empty());
    }

    let mut settings = Settings::from_store(object(json!({
        "openaiCompatibleBaseURL": " http://localhost:9000 ",
        "openaiCompatibleModelId": " legacy ",
    })));
    assert_eq!(settings.custom_endpoints[0].context_limit, 128_000.0);
    assert_eq!(settings.custom_endpoints[0].model_id, " legacy ");

    settings.reset(&["customEndpoints".into()]).unwrap();
    assert!(Settings::from_store(object(to_value(settings).unwrap()))
        .custom_endpoints
        .is_empty());
}

#[test]
fn renderer_migration_and_other_legacy_coercions() {
    for (old, new) in [
        (json!("auto"), TerminalRenderer::Auto),
        (json!("webgl"), TerminalRenderer::Webgl),
        (json!("webgpu"), TerminalRenderer::Webgpu),
        (json!("canvas"), TerminalRenderer::Auto),
        (json!(3), TerminalRenderer::Auto),
        (Value::Null, TerminalRenderer::Auto),
    ] {
        let settings = Settings::from_store(object(json!({"terminalRenderer": old})));
        assert_eq!(settings.terminal_renderer, new);
    }

    let settings = Settings::from_store(object(json!({
        "backgroundOpacity": false,
        "backgroundBlur": "large",
        "defaultModelId": "unknown",
        "editorTheme": "unknown",
        "terminalScreenReader": 1,
        "terminalCursorStyle": "unknown",
        "terminalFontWeight": "700",
        "terminalScrollSpeed": 2.346,
        "terminalMacOptionAsAlt": true,
        "terminalScrollback": 1,
    })));
    assert_eq!(settings.background_opacity, 0.7);
    assert_eq!(settings.background_blur, 16);
    assert_eq!(settings.default_model_id, "gpt-5.4-mini");
    assert_eq!(settings.editor_theme, EditorTheme::Auto);
    assert!(!settings.terminal_screen_reader);
    assert_eq!(settings.terminal_cursor_style, TerminalCursorStyle::Bar);
    assert_eq!(settings.terminal_font_weight, TerminalFontWeight::Normal);
    assert_eq!(settings.terminal_scroll_speed, 2.35);
    assert_eq!(settings.terminal_mac_option_as_alt, MacOptionAsAlt::Off);
    assert_eq!(settings.terminal_scrollback, 200);
}

#[test]
fn every_setting_accepts_its_default_and_reports_wrong_types() {
    let mut settings = Settings::default();
    let defaults = fixture(include_str!("fixtures/defaults.json"));
    settings.apply_patch(defaults.clone()).unwrap();

    let invalid = defaults
        .into_iter()
        .map(|(key, default)| {
            let invalid = if default.is_object() {
                json!(true)
            } else {
                json!({})
            };
            (key, invalid)
        })
        .collect();
    let errors = settings.apply_patch(invalid).unwrap_err();
    assert_eq!(errors.len(), Settings::KEYS.len());
    for key in Settings::KEYS {
        assert!(errors.contains_key(*key), "missing field error for {key}");
    }
    assert_eq!(settings, Settings::default());
}

#[test]
fn rejected_patch_reports_range_choice_and_domain_errors_atomically() {
    let mut settings = Settings::default();
    let patch = object(json!({
        "theme": "sepia",
        "backgroundKind": "solid",
        "backgroundOpacity": 1.01,
        "backgroundBlur": 0.5,
        "defaultModelId": "removed",
        "editorTheme": "system",
        "editorFontSize": 7,
        "autocompleteTrigger": "always",
        "autocompleteProvider": "unknown",
        "openaiCompatibleContextLimit": 999,
        "customEndpoints": [
            { "id": "same", "name": "", "baseURL": "", "modelId": "", "contextLimit": 1000 },
            { "id": "same", "name": "", "baseURL": "", "modelId": "", "contextLimit": 1000 }
        ],
        "sttProvider": "lmstudio",
        "favoriteModelIds": ["removed"],
        "recentModelIds": ["removed"],
        "editorWordWrapColumn": 501,
        "terminalRenderer": "canvas",
        "terminalCursorStyle": "caret",
        "terminalFontWeight": "900",
        "terminalLetterSpacing": -11,
        "terminalFontSize": 32.5,
        "terminalScrollback": 50001,
        "terminalScrollSpeed": 0.09,
        "terminalMacOptionAsAlt": "on",
        "zoomLevel": 2.01,
        "agentLaunchCommands": {
            "claude": "claude\nmore",
            "codex": "codex",
            "gemini": "gemini",
            "pi": "pi",
            "opencode": "opencode",
            "grok": "grok"
        },
        "defaultWorkspaceEnv": "wsl: ",
        "shortcuts": {"missing.action": []},
        "editorAutoSaveDelay": 99,
        "editorFormatter": "fmt",
        "editorFormatterByLang": {"rust": "fmt"},
        "lspActivation": {"rust-analyzer": "disabled"},
        "lspCustomServers": [
            { "id": "zls", "name": "", "command": "zls", "args": [], "languages": {}, "rootMarkers": [] }
        ],
        "unrecognizedSetting": true,
        "schemaVersion": 25,
        "showHidden": true
    }));
    let errors = settings.apply_patch(patch.clone()).unwrap_err();
    assert_eq!(errors.len(), patch.len() - 1);
    assert!(!errors.contains_key("showHidden"));
    assert_eq!(settings, Settings::default());
}

#[test]
fn line_height_matches_disk_precision() {
    let mut settings = Settings::default();
    settings
        .apply_patch(object(json!({"terminalLineHeight": 1.734})))
        .unwrap();
    assert_eq!(settings.terminal_line_height, 1.73);
}

#[test]
fn patches_keep_null_distinct_from_absence() {
    let mut settings = Settings::from_store(object(json!({
        "backgroundImageId": "image-a",
        "lastWslDistro": "Ubuntu",
        "showHidden": true,
        "schemaVersion": 42,
        "futureKey": [true, null]
    })));
    let patch: SettingsPatch = serde_json::from_value(json!({"backgroundImageId": null})).unwrap();
    settings.apply_patch(patch.0).unwrap();
    assert_eq!(settings.background_image_id, None);
    assert_eq!(settings.last_wsl_distro.as_deref(), Some("Ubuntu"));
    assert!(settings.show_hidden);

    let unchanged = settings.clone();
    let errors = settings
        .reset(&["showHidden".into(), "futureKey".into()])
        .unwrap_err();
    assert!(errors.contains_key("futureKey"));
    assert_eq!(settings, unchanged);

    settings
        .reset(&["showHidden".into(), "lastWslDistro".into()])
        .unwrap();
    assert!(!settings.show_hidden);
    assert_eq!(settings.last_wsl_distro, None);
    let raw = to_value(&settings).unwrap();
    assert_eq!(raw["schemaVersion"], 42);
    assert_eq!(raw["futureKey"], json!([true, null]));
}

#[test]
fn groq_requires_the_catalog_and_other_providers_keep_runtime_models() {
    let mut settings = Settings::default();
    settings
        .apply_patch(object(json!({
            "autocompleteProvider": "ollama",
            "autocompleteModelId": "private-coder"
        })))
        .unwrap();
    let errors = settings
        .apply_patch(object(json!({
            "autocompleteProvider": "groq",
            "autocompleteModelId": "private-coder"
        })))
        .unwrap_err();
    assert!(errors.contains_key("autocompleteModelId"));
    assert_eq!(settings.autocomplete_provider, AutocompleteProvider::Ollama);

    settings
        .apply_patch(object(json!({"autocompleteProvider": "groq"})))
        .unwrap();
    assert_eq!(settings.autocomplete_model_id, "openai/gpt-oss-20b");
    settings
        .apply_patch(object(json!({"autocompleteModelId": ""})))
        .unwrap();
    assert!(settings.autocomplete_model_id.is_empty());
}

#[test]
fn favorites_and_recents_keep_only_available_catalog_and_endpoint_models() {
    let mut settings = Settings::default();
    settings
        .apply_patch(object(json!({
            "customEndpoints":[
                { "id": "local", "name": "", "baseURL": "", "modelId": "", "contextLimit": 128000 }
            ],
            "favoriteModelIds": ["compat-local"],
            "recentModelIds": ["compat-local", "gpt-5.4-mini"]
        })))
        .unwrap();
    let mut raw = object(to_value(&settings).unwrap());
    raw.insert(
        "favoriteModelIds".into(),
        json!(["compat-local", "compat-missing"]),
    );
    assert_eq!(Settings::from_store(raw), settings);
    assert!(settings
        .apply_patch(object(json!({"favoriteModelIds":["compat-missing"]})))
        .is_err());

    settings
        .apply_patch(object(json!({"customEndpoints":[]})))
        .unwrap();
    assert!(settings.favorite_model_ids.is_empty());
    assert_eq!(settings.recent_model_ids, ["gpt-5.4-mini"]);
}

#[test]
fn edits_shortcuts_without_rejecting_untouched_legacy_conflicts() {
    let mut settings = Settings::from_store(object(json!({
        "shortcuts": {
            "tab.new": [{"key": "p", "meta": true}],
            "tab.close": [{"key": "P", "meta": true}]
        }
    })));
    let mut shortcuts = serde_json::to_value(&settings.shortcuts).unwrap();
    shortcuts["settings.open"] = json!([{"key": "F8", "meta": true}]);
    settings
        .apply_patch(Map::from_iter([("shortcuts".into(), shortcuts.clone())]))
        .unwrap();

    shortcuts["settings.open"] = json!([{"key": "p", "meta": true}]);
    assert!(settings
        .apply_patch(Map::from_iter([("shortcuts".into(), shortcuts.clone())]))
        .unwrap_err()
        .contains_key("shortcuts"));

    shortcuts["settings.open"] = json!([{"key": "F8", "meta": true}]);
    shortcuts["tab.new"] = json!([{"key": "p", "meta": true}, {"key": "p", "meta": true}]);
    assert!(settings
        .apply_patch(Map::from_iter([("shortcuts".into(), shortcuts)]))
        .unwrap_err()
        .contains_key("shortcuts"));
}

#[test]
fn chat_model_selection_follows_custom_endpoint_lifetime() {
    let endpoint = |id: &str| {
        json!({
            "id": id, "name": id, "baseURL": "http://localhost:8080",
            "modelId": "local", "contextLimit": 32000,
        })
    };
    let mut settings = Settings::default();
    settings
        .apply_patch(object(json!({
            "defaultModelId": "compat-one", "customEndpoints": [endpoint("one"), endpoint("two")]
        })))
        .unwrap();
    let mut restored = Settings::from_store(object(serde_json::to_value(settings).unwrap()));
    assert_eq!(restored.default_model_id, "compat-one");
    restored
        .apply_patch(object(json!({"customEndpoints": [endpoint("two")]})))
        .unwrap();
    assert_eq!(restored.default_model_id, "compat-two");
    assert!(restored
        .apply_patch(object(json!({"defaultModelId": "compat-one"})))
        .is_err());
    restored
        .apply_patch(object(json!({"customEndpoints": []})))
        .unwrap();
    assert_eq!(
        restored.default_model_id,
        Settings::default().default_model_id
    );
}

#[test]
fn the_deepseek_model_keeps_its_place_under_its_new_name() {
    let settings = Settings::from_store(object(json!({
        "defaultModelId": "deepseek-v4-flash",
        "favoriteModelIds": ["deepseek-v4-flash"],
        "recentModelIds": ["deepseek-v4-flash", "gpt-5.4-mini"]
    })));
    assert_eq!(settings.default_model_id, "deepseek-flash");
    assert_eq!(settings.favorite_model_ids, ["deepseek-flash"]);
    assert_eq!(
        settings.recent_model_ids,
        ["deepseek-flash", "gpt-5.4-mini"]
    );
}
