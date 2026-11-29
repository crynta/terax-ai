use serde_json::json;

use super::{load_shortcuts, parse_shortcuts_for_platform, ShortcutId};

#[test]
fn preserves_logical_key_modifiers_and_explicitly_disabled_actions() {
    let overrides = json!({
        "tab.new": [{"key": "Ó", "meta": true, "ctrl": false}],
        "tab.close": []
    });
    let parsed = parse_shortcuts_for_platform(&overrides, true).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), overrides);
}

#[test]
fn rejects_unknown_actions_and_invalid_binding_shapes() {
    for raw in [
        json!({"unknown": []}),
        json!({"tab.selectByIndex": []}),
        json!({"tab.new": 1}),
        json!({"tab.new": [{}]}),
        json!({"tab.new": [{"key": "x", "ctrl": null}]}),
        json!({"tab.new": [{"key": "x", "ctrl": "yes"}]}),
        json!({"tab.new": [{"key": "x", "shift": true}]}),
        json!({"tab.new": [{"key": "Tab", "shift": true}]}),
        json!({"tab.new": [{"key": "Dead", "alt": true}]}),
    ] {
        assert!(parse_shortcuts_for_platform(&raw, true).is_err(), "{raw}");
    }
}

#[test]
fn rejects_case_insensitive_duplicates_in_overlapping_scopes() {
    let duplicated = json!({
        "editor.save": [{"key": "S", "ctrl": true}],
        "tab.new": [{"key": "s", "ctrl": true, "shift": false}]
    });
    let error = parse_shortcuts_for_platform(&duplicated, false).unwrap_err();
    assert_eq!(error, "tab.new[0] conflicts with editor.save");

    let repeated = json!({"tab.new": [{"key": "F9", "shift": true}, {"key": "f9", "shift": true}]});
    assert!(parse_shortcuts_for_platform(&repeated, false).is_err());
}

#[test]
fn permits_disjoint_scopes_documented_overlap_and_default_overrides() {
    let scoped = json!({
        "editor.save": [{"key": "S", "meta": true}],
        "blocks.next": [{"key": "s", "meta": true}],
        "tab.new": [{"key": "W", "meta": true}],
        "terminal.clear": [{"key": "K", "meta": true}],
        "commandPalette.open": [{"key": "k", "meta": true}]
    });
    assert!(parse_shortcuts_for_platform(&scoped, true).is_ok());
}

#[test]
fn protects_platform_numbered_tab_jumps() {
    let mac = json!({"tab.new": [{"key": "9", "meta": true}]});
    let windows_linux = json!({"tab.new": [{"key": "@", "ctrl": true, "shift": true}]});
    assert!(parse_shortcuts_for_platform(&mac, true).is_err());
    assert!(parse_shortcuts_for_platform(&mac, false).is_ok());
    assert!(parse_shortcuts_for_platform(&windows_linux, false).is_err());
    assert!(parse_shortcuts_for_platform(&windows_linux, true).is_ok());
}

#[test]
fn loads_legacy_overlap_and_filters_invalid_legacy_values_individually() {
    let legacy = json!({
        "unknown": [{"key": "r", "ctrl": true}],
        "tab.new": [{"key": "p", "meta": true}, {"key": 1}],
        "tab.close": [{"key": "P", "meta": true}],
        "tab.next": [],
        "tab.prev": [{}]
    });
    let loaded = load_shortcuts(&legacy);
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[&ShortcutId::TabNew].len(), 1);
    assert_eq!(loaded[&ShortcutId::TabClose].len(), 1);
    assert!(loaded[&ShortcutId::TabNext].is_empty());
}
