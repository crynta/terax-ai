use serde_json::{json, Value};

use super::{validate_theme, Theme, ThemeVariants};

#[test]
fn trims_and_sanitizes_legacy_imports() {
    let raw = json!({
        "id": "test-theme",
        "name": "  Test Theme\u{feff}",
        "author": false,
        "description": "  leave intact  ",
        "unknown": "discard",
        "variants": {
            "dark": {
                "terminal": {
                    "background": "",
                    "fontFamily": "  JetBrains Mono  ",
                    "fontSize": 16.0,
                    "fontWeight": "600",
                    "futureKey": "discard"
                }
            },
            "futureMode": 0
        },
        "editorTheme": {"dark": "tokyo", "light": 1}
    });

    let theme = validate_theme(&raw).unwrap();
    assert_eq!(
        serde_json::to_value(&theme).unwrap(),
        json!({
            "id": "test-theme",
            "name": "Test Theme",
            "description": "  leave intact  ",
            "variants": {
                "dark": {
                    "colors": {},
                    "terminal": {
                        "background": "",
                        "fontFamily": "JetBrains Mono",
                        "fontSize": 16,
                        "fontWeight": "600"
                    }
                }
            },
            "editorTheme": {"dark": "tokyo"}
        })
    );
    assert_eq!(theme.clone().validate().unwrap(), theme);
}

#[test]
fn requires_an_id_name_and_variant() {
    let minimal = json!({"id": "ab", "name": "Test Theme", "variants": {"dark": {}}});
    assert!(validate_theme(&minimal).is_ok());
    assert!(validate_theme(&Value::Null).is_err());

    for id in [
        "a",
        "-leading",
        "Bad",
        "with space",
        "naïve",
        &"a".repeat(65),
    ] {
        let mut raw = minimal.clone();
        raw["id"] = json!(id);
        assert!(validate_theme(&raw).is_err(), "{raw}");
    }
    for (key, value) in [
        ("name", json!("  ")),
        ("variants", json!({})),
        ("variants", json!({"light": null})),
        ("variants", json!([])),
    ] {
        let mut raw = minimal.clone();
        raw[key] = value;
        assert!(validate_theme(&raw).is_err(), "{raw}");
    }
}

#[test]
fn validates_color_keys_and_palette_shape() {
    for (variant, expected) in [
        (json!({"colors": {"nope": "#fff"}}), "colors.nope"),
        (json!({"colors": {"radius": ""}}), "colors.radius"),
        (json!({"colors": null}), "colors"),
        (json!({"terminal": null}), "terminal"),
        (
            json!({"terminal": {"cursorAccent": 0}}),
            "terminal.cursorAccent",
        ),
        (
            json!({"terminal": {"fontFamily": " "}}),
            "terminal.fontFamily",
        ),
        (
            json!({"terminal": {"fontWeight": "heavy"}}),
            "terminal.fontWeight",
        ),
        (json!({"terminal": {"fontSize": 7}}), "terminal.fontSize"),
        (json!({"terminal": {"fontSize": 33}}), "terminal.fontSize"),
        (json!({"terminal": {"fontSize": 12.5}}), "terminal.fontSize"),
        (json!({"terminal": {"ansi": ["#fff"]}}), "terminal.ansi"),
        (
            json!({"terminal": {"ansi": vec![0; 16]}}),
            "terminal.ansi[0]",
        ),
    ] {
        let raw = json!({"id": "ok", "name": "Name", "variants": {"light": variant}});
        let error = validate_theme(&raw).unwrap_err();
        assert!(
            error.starts_with(&format!("variants.light.{expected}")),
            "{error}"
        );
    }
}

#[test]
fn typed_themes_still_require_validation_before_persistence() {
    let raw = json!({
        "id": "ok", "name": "Name",
        "variants": {"light": {"terminal": {"fontSize": 8}}}
    });
    let mut unchecked: Theme = serde_json::from_value(raw).unwrap();
    let ThemeVariants::Light { light, .. } = &mut unchecked.variants else {
        panic!("expected a light variant");
    };
    light.terminal.font_size = Some(7);
    assert!(unchecked
        .validate()
        .unwrap_err()
        .starts_with("variants.light.terminal.fontSize"));
}

#[test]
fn ipc_deserialization_validates_before_discarding_unknown_values() {
    let mut raw = json!({
        "id": "ok", "name": "Name", "author": 0,
        "variants": {"light": {"colors": {"background": "#fff"}}}
    });
    let theme: Theme = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(theme.author, None);

    raw["variants"]["light"]["colors"]["unexpected"] = json!("#000");
    let error = serde_json::from_value::<Theme>(raw.clone()).unwrap_err();
    assert!(error
        .to_string()
        .contains("variants.light.colors.unexpected"));

    raw["variants"]["light"]["colors"] = json!({"background": null});
    let error = serde_json::from_value::<Theme>(raw).unwrap_err();
    assert!(error
        .to_string()
        .contains("variants.light.colors.background"));
}
