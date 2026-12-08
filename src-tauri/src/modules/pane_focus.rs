//! Tells MenuTools that the user has seen an agent's finished turn. MenuTools
//! tracks agent sessions on its own and keeps a finished one "to check" until
//! the user acts on it; looking at the pane in Terax is one such act, and only
//! Terax can see it. The window reports the pane the moment its agent model
//! marks the turn seen, this finds the pane's shell, and MenuTools checks the
//! sessions running under that shell (`paneSeen`).

use serde_json::{json, Value};

/// MenuTools answers from state it already holds; a slow or absent reply is
/// dropped, never retried.
#[cfg(target_os = "macos")]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// The shell pid of the local terminal in pane `leaf`.
pub fn shell_of(leaf: u32, shells: &[(u32, u32)]) -> Option<u32> {
    shells
        .iter()
        .find(|(shell, pane)| *pane == leaf && *shell > 1)
        .map(|(shell, _)| *shell)
}

pub fn request(shell: u32) -> Value {
    json!({
        "method": "action",
        "params": { "name": "paneSeen", "pid": shell },
    })
}

/// Fire and forget: MenuTools not running is the usual case on most Macs.
#[tauri::command]
pub fn menutools_pane_seen(app: tauri::AppHandle, leaf_id: u32) {
    #[cfg(target_os = "macos")]
    {
        use tauri::Manager;

        let shells = app
            .try_state::<crate::modules::pty::PtyState>()
            .map(|pty| pty.shell_panes())
            .unwrap_or_default();
        let Some(shell) = shell_of(leaf_id, &shells) else {
            return;
        };
        let Some(path) = crate::modules::mobile::mac::socket_path() else {
            return;
        };
        tauri::async_runtime::spawn_blocking(move || {
            let _ = crate::modules::mobile::mac::call(&path, &request(shell), TIMEOUT);
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, leaf_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_shell_of_a_pane() {
        let shells = [(300, 7), (400, 8)];
        assert_eq!(shell_of(8, &shells), Some(400));
        assert_eq!(shell_of(9, &shells), None);
        assert_eq!(shell_of(7, &[(0, 7), (1, 7)]), None);
    }

    #[test]
    fn tells_menutools_the_pane_was_seen() {
        assert_eq!(
            request(4242),
            json!({"method":"action","params":{"name":"paneSeen","pid":4242}})
        );
    }
}
