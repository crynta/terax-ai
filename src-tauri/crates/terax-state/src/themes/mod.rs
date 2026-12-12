use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use specta::Type;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub variants: ThemeVariants,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_theme: Option<ThemeEditorVariants>,
}

// The Specta field overrides already describe a non-null value. Use the
// qualified Serde predicate so the exporter does not strip a second Option.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(untagged)]
pub enum ThemeVariants {
    Light {
        light: ThemeVariant,
        #[serde(skip_serializing_if = "std::option::Option::is_none")]
        #[specta(optional, type = ThemeVariant)]
        dark: Option<ThemeVariant>,
    },
    Dark {
        dark: ThemeVariant,
        #[serde(skip_serializing_if = "std::option::Option::is_none")]
        #[specta(optional, type = ThemeVariant)]
        light: Option<ThemeVariant>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ThemeEditorVariants {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ThemeVariant {
    #[serde(default)]
    pub colors: ThemeColors,
    #[serde(default)]
    pub terminal: ThemeTerminalPalette,
}

macro_rules! theme_strings {
    ($name:ident, { $($field:ident => $key:literal),+ $(,)? } $(, $extra:tt)?) => {
        theme_strings!(@struct $name { $($field => $key),+ } $($extra)?);
        impl $name {
            const STRING_KEYS: &'static [&'static str] = &[$($key),+];
        }
    };
    (@struct $name:ident { $($field:ident => $key:literal),+ } $({$($extra:tt)*})?) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
        #[serde(rename_all = "camelCase")]
        pub struct $name {
            $(
                #[serde(default, skip_serializing_if = "std::option::Option::is_none")]
                #[specta(optional, type = String)]
                pub $field: Option<String>,
            )+
            $($($extra)*)?
        }
    };
}

theme_strings!(ThemeColors, {
    background => "background",
    foreground => "foreground",
    card => "card",
    card_foreground => "cardForeground",
    popover => "popover",
    popover_foreground => "popoverForeground",
    primary => "primary",
    primary_foreground => "primaryForeground",
    secondary => "secondary",
    secondary_foreground => "secondaryForeground",
    muted => "muted",
    muted_foreground => "mutedForeground",
    accent => "accent",
    accent_foreground => "accentForeground",
    destructive => "destructive",
    border => "border",
    input => "input",
    ring => "ring",
    sidebar => "sidebar",
    sidebar_foreground => "sidebarForeground",
    sidebar_primary => "sidebarPrimary",
    sidebar_primary_foreground => "sidebarPrimaryForeground",
    sidebar_accent => "sidebarAccent",
    sidebar_accent_foreground => "sidebarAccentForeground",
    sidebar_border => "sidebarBorder",
    sidebar_ring => "sidebarRing",
    radius => "radius",
});

type AnsiPalette = [String; 16];

theme_strings!(ThemeTerminalPalette, {
    background => "background",
    foreground => "foreground",
    cursor => "cursor",
    cursor_accent => "cursorAccent",
    selection => "selection",
}, {
    #[serde(default, skip_serializing_if = "std::option::Option::is_none")]
    #[specta(optional, type = String)]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "std::option::Option::is_none")]
    #[specta(optional, type = String)]
    pub font_weight: Option<String>,
    #[serde(default, skip_serializing_if = "std::option::Option::is_none")]
    #[specta(optional, type = u8)]
    pub font_size: Option<u8>,
    #[serde(default, skip_serializing_if = "std::option::Option::is_none")]
    #[specta(optional, type = AnsiPalette)]
    pub ansi: Option<AnsiPalette>,
});

fn trim_text(value: &str) -> &str {
    // ECMAScript trim includes BOM and excludes NEL.
    value.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

fn non_empty_text(value: Option<&Value>) -> Option<&str> {
    value?
        .as_str()
        .map(trim_text)
        .filter(|text| !text.is_empty())
}

fn parse_variant(raw: &Value, path: &str) -> Result<ThemeVariant, String> {
    let raw = raw
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))?;
    let colors = if let Some(colors) = raw.get("colors") {
        let colors = colors
            .as_object()
            .ok_or_else(|| format!("{path}.colors must be an object"))?;
        for (key, value) in colors {
            if !ThemeColors::STRING_KEYS.contains(&key.as_str()) {
                return Err(format!("{path}.colors.{key} is not a recognized color key"));
            }
            if !value.as_str().is_some_and(|value| !value.is_empty()) {
                return Err(format!("{path}.colors.{key} must be a non-empty string"));
            }
        }
        serde_json::from_value(Value::Object(colors.clone())).map_err(|e| e.to_string())?
    } else {
        ThemeColors::default()
    };
    let terminal = raw
        .get("terminal")
        .map(|terminal| parse_terminal(terminal, &format!("{path}.terminal")))
        .transpose()?
        .unwrap_or_default();
    Ok(ThemeVariant { colors, terminal })
}

fn parse_terminal(raw: &Value, path: &str) -> Result<ThemeTerminalPalette, String> {
    let raw = raw
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))?;
    let mut sanitized = serde_json::Map::new();
    for &key in ThemeTerminalPalette::STRING_KEYS {
        if let Some(value) = raw.get(key) {
            if !value.is_string() {
                return Err(format!("{path}.{key} must be a string"));
            }
            sanitized.insert(key.into(), value.clone());
        }
    }
    if let Some(value) = raw.get("fontFamily") {
        let family = non_empty_text(Some(value))
            .ok_or_else(|| format!("{path}.fontFamily must be a non-empty string"))?;
        sanitized.insert("fontFamily".into(), Value::from(family));
    }
    if let Some(value) = raw.get("fontWeight") {
        if !matches!(
            value.as_str(),
            Some(
                "normal"
                    | "bold"
                    | "100"
                    | "200"
                    | "300"
                    | "400"
                    | "500"
                    | "600"
                    | "700"
                    | "800"
                    | "900"
            )
        ) {
            return Err(format!(
                "{path}.fontWeight must be normal, bold, or a weight from 100 to 900"
            ));
        }
        sanitized.insert("fontWeight".into(), value.clone());
    }
    if let Some(value) = raw.get("fontSize") {
        let size = value
            .as_f64()
            .filter(|size| size.fract() == 0.0 && (8.0..=32.0).contains(size))
            .ok_or_else(|| format!("{path}.fontSize must be an integer from 8 to 32"))?;
        sanitized.insert("fontSize".into(), Value::from(size as u8));
    }
    if let Some(value) = raw.get("ansi") {
        let ansi = value
            .as_array()
            .filter(|ansi| ansi.len() == 16)
            .ok_or_else(|| format!("{path}.ansi must be an array of 16 strings"))?;
        if let Some(index) = ansi.iter().position(|color| !color.is_string()) {
            return Err(format!("{path}.ansi[{index}] must be a string"));
        }
        sanitized.insert("ansi".into(), value.clone());
    }
    serde_json::from_value(Value::Object(sanitized)).map_err(|e| e.to_string())
}

pub fn validate_theme(raw: &Value) -> Result<Theme, String> {
    let raw = raw.as_object().ok_or("Theme must be a JSON object")?;
    let id = raw
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| {
            (2..=64).contains(&id.len())
                && !id.starts_with('-')
                && id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
        .ok_or("id must be a kebab-case string (a-z, 0-9, -)")?;
    let name = non_empty_text(raw.get("name")).ok_or("name must be a non-empty string")?;
    let variants = raw
        .get("variants")
        .and_then(Value::as_object)
        .ok_or("variants must be an object")?;
    let variant = |mode: &str| {
        variants
            .get(mode)
            .map(|raw| parse_variant(raw, &format!("variants.{mode}")))
            .transpose()
    };
    let variants = match (variant("light")?, variant("dark")?) {
        (Some(light), dark) => ThemeVariants::Light { light, dark },
        (light, Some(dark)) => ThemeVariants::Dark { dark, light },
        (None, None) => return Err("variants must contain at least one of: light, dark".into()),
    };
    let optional_text = |key: &str| raw.get(key).and_then(Value::as_str).map(str::to_owned);
    let editor_theme = raw
        .get("editorTheme")
        .and_then(Value::as_object)
        .and_then(|editor| {
            let editor_value =
                |mode: &str| editor.get(mode).and_then(Value::as_str).map(str::to_owned);
            let light = editor_value("light");
            let dark = editor_value("dark");
            if light.as_deref().unwrap_or("").is_empty() && dark.as_deref().unwrap_or("").is_empty()
            {
                return None;
            }
            Some(ThemeEditorVariants { light, dark })
        });
    Ok(Theme {
        id: id.into(),
        name: name.into(),
        variants,
        author: optional_text("author"),
        description: optional_text("description"),
        editor_theme,
    })
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        validate_theme(&Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl Theme {
    pub fn validate(self) -> Result<Self, String> {
        validate_theme(&serde_json::to_value(self).map_err(|e| e.to_string())?)
    }
}

#[cfg(test)]
#[path = "tests/validation.rs"]
mod tests;
