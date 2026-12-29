//! The `statusLine` entry in Claude's settings, the only supported way to learn
//! the account's limits. The reviewed setup adds it, unless the person has one
//! or has turned the limits off. Turning them off removes only this entry.
use super::*;
use crate::modules::state_stream::StateStream;
use tauri::Manager;
use terax_state::settings_store::SettingsStore;

/// Silent and always successful: Claude shows what it prints, and blanks the
/// line when it fails. Outside Terax `TERAX_CLI` is empty and nothing runs.
const COMMAND: &str =
    r#"[ -x "$TERAX_CLI" ] && "$TERAX_CLI" hook claude status >/dev/null 2>&1; true"#;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum StatusLineState {
    Off,
    On,
    /// Someone else's entry, or ours after the person changed it.
    Theirs,
    Unavailable,
}

fn entry() -> Value {
    json!({ "type": "command", "command": COMMAND })
}

fn state(text: Option<&str>) -> Result<StatusLineState, String> {
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
        return Ok(StatusLineState::Off);
    };
    Ok(match agent_json::member(text, &["statusLine"])? {
        None => StatusLineState::Off,
        Some(found) if found == entry() => StatusLineState::On,
        Some(_) => StatusLineState::Theirs,
    })
}

/// The settings with our entry, where there is room for it.
pub(super) fn with(text: &str) -> Result<String, String> {
    if cfg!(windows) || state(Some(text))? != StatusLineState::Off {
        return Ok(text.into());
    }
    agent_json::set_member(text, &["statusLine"], &entry(), false, None)
}

/// The settings without our entry. Any other one stays.
pub(super) fn without(text: &str) -> Result<String, String> {
    if state(Some(text))? != StatusLineState::On {
        return Ok(text.into());
    }
    agent_json::set_member(text, &["statusLine"], &entry(), true, None)
}

/// What the person chose, which holds until they choose again.
pub(crate) fn chosen(app: &tauri::AppHandle) -> bool {
    app.state::<SettingsStore>()
        .read_settings(|settings| settings.claude_usage_limits)
}

/// Reads the entry, and takes it out when it is ours to remove.
fn look(path: &Path, remove: bool) -> Result<StatusLineState, String> {
    let named = |error: String| format!("{}: {error}", path.display());
    let text = read_existing(path)?;
    let current = state(text.as_deref()).map_err(named)?;
    if !remove || current != StatusLineState::On {
        return Ok(current);
    }
    let out = without(text.as_deref().unwrap_or_default()).map_err(named)?;
    write_checked(path, &out, || {
        if read_existing(path)? == text {
            Ok(())
        } else {
            Err("Claude’s settings changed meanwhile. Try again.".into())
        }
    })?;
    Ok(StatusLineState::Off)
}

/// `enabled` of null only reads. False removes our entry. True writes nothing
/// to Claude's settings: it lets the next reviewed setup add the entry.
#[tauri::command]
#[specta::specta]
pub async fn settings_claude_status_line(
    app: tauri::AppHandle,
    enabled: Option<bool>,
) -> Result<StatusLineState, String> {
    // Claude runs a status line through Git Bash or PowerShell and takes no
    // choice between them, so one command cannot serve both.
    if cfg!(windows) {
        return Ok(StatusLineState::Unavailable);
    }
    crate::modules::fs::blocking(move || {
        let _lock = enabled.is_some().then(|| setup::lock(&app)).transpose()?;
        if let Some(enabled) = enabled {
            let choice = json!({ "claudeUsageLimits": enabled });
            app.state::<SettingsStore>()
                .update(choice.as_object().cloned().unwrap_or_default())
                .map_err(|errors| errors.into_values().collect::<Vec<_>>().join(" "))?;
        }
        let state = look(&config_path("claude")?, enabled == Some(false))?;
        if let Some((enabled, stream)) = enabled.zip(app.try_state::<StateStream>()) {
            if enabled {
                stream.found.wake();
            } else {
                stream.found.forget_reports();
            }
        }
        Ok(state)
    })
    .await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::process::{Command, Stdio};
    use StatusLineState::{Off, On, Theirs};

    fn settings(initial: Option<&str>) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        if let Some(text) = initial {
            fs::write(&path, text).unwrap();
        }
        (dir, path)
    }

    fn add(path: &Path) {
        let text = fs::read_to_string(path).unwrap();
        fs::write(path, with(&text).unwrap()).unwrap();
    }

    #[test]
    fn the_setup_adds_one_entry_and_off_removes_exactly_it() {
        for initial in [
            "{}\n",
            "{\n  \"model\": \"opus\",\n  \"unknown\": [1, 2]\n}\n",
            "{\n\t// mine\n\t\"env\": {\"A\": \"1\"}\n}",
        ] {
            let (_dir, path) = settings(Some(initial));
            assert_eq!(look(&path, false), Ok(Off));
            add(&path);
            assert_eq!(look(&path, false), Ok(On));
            let on = fs::read_to_string(&path).unwrap();
            assert_eq!(
                agent_json::member(&on, &["statusLine"]).unwrap(),
                Some(entry())
            );
            add(&path);
            assert_eq!(fs::read_to_string(&path).unwrap(), on);
            assert_eq!(look(&path, true), Ok(Off));
            assert_eq!(fs::read_to_string(&path).unwrap(), initial);
        }
        let (dir, path) = settings(None);
        assert_eq!(look(&path, true), Ok(Off));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_status_line_that_is_not_ours_is_never_touched() {
        let existing = "{\"statusLine\":{\"type\":\"command\",\"command\":\"~/line.sh\"}}";
        let padded = json!({"statusLine":{"type":"command","command":COMMAND,"padding":2}});
        let edited = json!({"statusLine":{"type":"command","command":format!("{COMMAND}; date")}});
        for theirs in [
            existing.to_string(),
            padded.to_string(),
            edited.to_string(),
            "{\"statusLine\":null}".into(),
        ] {
            let (_dir, path) = settings(Some(&theirs));
            for remove in [false, true] {
                assert_eq!(look(&path, remove), Ok(Theirs), "{theirs}");
                assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
            }
            assert_eq!(with(&theirs).unwrap(), theirs);
            assert_eq!(without(&theirs).unwrap(), theirs);
        }
        for broken in ["not json", "[]", "{\"statusLine\":"] {
            let (_dir, path) = settings(Some(broken));
            assert!(look(&path, true).is_err(), "{broken}");
            assert!(with(broken).is_err(), "{broken}");
            assert_eq!(fs::read_to_string(&path).unwrap(), broken);
        }
    }

    #[test]
    fn the_command_is_silent_and_succeeds_inside_and_outside_terax() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("a cli");
        let calls = dir.path().join("calls");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >>'{}'\necho noise\necho noise >&2\nexit 3\n",
            calls.display()
        );
        fs::write(&cli, script).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
        for value in [None, Some(""), Some("/nowhere/terax"), cli.to_str()] {
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", COMMAND])
                .env_remove("TERAX_CLI")
                .stdin(Stdio::null());
            if let Some(value) = value {
                command.env("TERAX_CLI", value);
            }
            let out = command.output().unwrap();
            assert!(out.status.success(), "{value:?}");
            assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{value:?}");
        }
        assert_eq!(fs::read_to_string(calls).unwrap(), "hook claude status\n");
    }
}
