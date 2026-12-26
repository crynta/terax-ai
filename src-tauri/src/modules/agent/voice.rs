//! How Claude's own voice is set up. Only reads, never writes.
use super::*;

#[derive(Debug, PartialEq)]
pub(crate) enum ClaudeVoice {
    Off,
    /// `tap` presses once to start and once to stop, otherwise the key is held.
    Key {
        bytes: Vec<u8>,
        tap: bool,
    },
    Note(String),
}

/// `project` is the folder Claude runs in. Its settings win, as in Claude.
pub(crate) fn claude_voice(project: Option<&Path>) -> Result<ClaudeVoice, String> {
    let path = config_path("claude")?;
    voice_at(path.parent().ok_or("No Claude folder")?, project)
}

fn voice_at(home: &Path, project: Option<&Path>) -> Result<ClaudeVoice, String> {
    let (mut on, mut tap) = (false, false);
    let mut files = vec![(true, home.join("settings.json"))];
    for file in ["settings.json", "settings.local.json"] {
        files.extend(project.map(|p| (false, p.join(".claude").join(file))));
    }
    for (own, path) in files {
        let text = match read_existing(&path) {
            Ok(Some(text)) => text,
            Err(error) if own => return Err(error),
            _ => continue,
        };
        let voice = match agent_json::member(&text, &["voice"]) {
            Ok(voice) => voice,
            Err(_) if own => return Err("Claude’s settings cannot be read.".into()),
            // Claude skips a broken project file too.
            Err(_) => continue,
        };
        let old = agent_json::member(&text, &["voiceEnabled"]).ok().flatten();
        let enabled = voice.as_ref().and_then(|v| v["enabled"].as_bool());
        on = enabled.or(old.and_then(|v| v.as_bool())).unwrap_or(on);
        if let Some(mode) = voice.as_ref().and_then(|v| v["mode"].as_str()) {
            tap = mode == "tap";
        }
    }
    if !on {
        return Ok(ClaudeVoice::Off);
    }
    let keys = read_existing(&home.join("keybindings.json"))?.unwrap_or_default();
    Ok(match push_to_talk(&keys) {
        None => ClaudeVoice::Note("Claude’s voice has no key. Type /keybindings.".into()),
        Some(key) => match press(&key) {
            Some(bytes) => ClaudeVoice::Key { bytes, tap },
            None => ClaudeVoice::Note(format!("Terax cannot press {key} for Claude’s voice.")),
        },
    })
}

/// A key of the person replaces Space. Space alone can also be taken away.
fn push_to_talk(text: &str) -> Option<String> {
    let blocks = agent_json::member(text, &["bindings"]).ok().flatten();
    let mut space = true;
    let mut own = None;
    for block in blocks.iter().flat_map(|b| b.as_array()).flatten() {
        if block["context"] != "Chat" {
            continue;
        }
        for (key, action) in block["bindings"].as_object().into_iter().flatten() {
            let talks = action == "voice:pushToTalk";
            if key.eq_ignore_ascii_case("space") {
                space = talks;
            } else if talks {
                own = Some(key.clone());
            } else if own.as_ref() == Some(key) {
                own = None;
            }
        }
    }
    own.or_else(|| space.then(|| "space".into()))
}

/// What a terminal sends for a key, where every terminal sends the same.
fn press(key: &str) -> Option<Vec<u8>> {
    let key = key.to_ascii_lowercase();
    if key == "space" {
        return Some(b" ".to_vec());
    }
    let (modifier, name) = key.rsplit_once('+').unwrap_or(("", &key));
    let &[byte] = name.as_bytes() else {
        return None;
    };
    match modifier {
        "" if byte.is_ascii_alphanumeric() => Some(vec![byte]),
        // Backspace, Tab, Enter and Enter again.
        "ctrl" | "control" if byte.is_ascii_lowercase() && !b"hijm".contains(&byte) => {
            Some(vec![byte & 0x1f])
        }
        "meta" | "alt" | "opt" | "option" if byte.is_ascii_alphanumeric() => Some(vec![0x1b, byte]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn read(mine: &str, keys: &str, project: &[(&str, &str)]) -> Result<ClaudeVoice, String> {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join(".claude")).unwrap();
        for (path, text) in [
            (home.path().join("settings.json"), mine),
            (home.path().join("keybindings.json"), keys),
        ] {
            if !text.is_empty() {
                fs::write(path, text).unwrap();
            }
        }
        for (file, text) in project {
            fs::write(folder.path().join(".claude").join(file), text).unwrap();
        }
        voice_at(home.path(), Some(folder.path()))
    }

    fn key(bytes: &[u8], tap: bool) -> Result<ClaudeVoice, String> {
        Ok(ClaudeVoice::Key {
            bytes: bytes.into(),
            tap,
        })
    }

    #[test]
    fn a_voice_that_is_off_or_unknown_is_never_pressed() {
        for off in [
            "",
            "{}",
            r#"{"voice":{"enabled":false,"mode":"hold"}}"#,
            r#"{"voice":{"mode":"tap"}}"#,
            r#"{"voice":true}"#,
        ] {
            assert_eq!(read(off, "", &[]), Ok(ClaudeVoice::Off), "{off}");
        }
        assert!(read("{ broken", "", &[]).is_err());
    }

    #[test]
    fn the_mode_and_the_project_are_read() {
        let hold = r#"{"voice":{"enabled":true,"mode":"hold"}}"#;
        assert_eq!(read(hold, "", &[]), key(b" ", false));
        assert_eq!(read(r#"{"voiceEnabled":true}"#, "", &[]), key(b" ", false));
        let tap = r#"{"voice":{"mode":"tap"}}"#;
        assert_eq!(read(hold, "", &[("settings.json", tap)]), key(b" ", true));
        let off = r#"{"voice":{"enabled":false}}"#;
        assert_eq!(
            read(
                hold,
                "",
                &[("settings.json", tap), ("settings.local.json", off)]
            ),
            Ok(ClaudeVoice::Off)
        );
        // Only a project file, with no settings of the person.
        assert_eq!(read("", "", &[("settings.json", hold)]), key(b" ", false));
        assert_eq!(
            read(hold, "", &[("settings.json", "{ broken")]),
            key(b" ", false)
        );
    }

    #[test]
    fn a_changed_key_is_pressed_only_when_it_is_certain() {
        let on = r#"{"voice":{"enabled":true}}"#;
        let bound = |key: &str| {
            format!(
                r#"{{"bindings":[{{"context":"Chat","bindings":{{"{key}":"voice:pushToTalk","space":null}}}}]}}"#
            )
        };
        for (name, bytes) in [
            ("meta+k", b"\x1bk".as_slice()),
            ("alt+K", b"\x1bk"),
            ("ctrl+x", b"\x18"),
            ("v", b"v"),
        ] {
            assert_eq!(read(on, &bound(name), &[]), key(bytes, false), "{name}");
        }
        for name in [
            "ctrl+m",
            "ctrl+i",
            "f5",
            "ctrl+shift+v",
            "ctrl+k v",
            "cmd+k",
        ] {
            assert!(
                matches!(read(on, &bound(name), &[]), Ok(ClaudeVoice::Note(note)) if note.contains(name)),
                "{name}"
            );
        }
        let none = r#"{"bindings":[{"context":"Chat","bindings":{"space":null}}]}"#;
        assert!(matches!(read(on, none, &[]), Ok(ClaudeVoice::Note(_))));
        let elsewhere = r#"{"bindings":[{"context":"Global","bindings":{"ctrl+t":"app:toggle"}}]}"#;
        assert_eq!(read(on, elsewhere, &[]), key(b" ", false));
    }
}
