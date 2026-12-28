//! Starts the Codex service the way Codex itself does it.
use super::*;
use crate::modules::proc::capture;
use std::path::Path;
use std::process::{Command, Stdio};

const LIMIT: Duration = Duration::from_secs(15);

pub(super) fn start() -> Result<()> {
    let binary = crate::modules::lsp::env::resolve_binary("codex").ok_or_else(|| {
        error(
            Code::NotInstalled,
            "Codex is not installed. Install it and try again.",
        )
    })?;
    start_with(&binary, LIMIT)
}

fn start_with(binary: &Path, limit: Duration) -> Result<()> {
    let failed = || {
        error(
            Code::ConnectorDown,
            "The Codex service did not start. Open Codex in a terminal once, then try again.",
        )
    };
    let mut cmd = Command::new(binary);
    cmd.args(["app-server", "daemon", "start"])
        .envs(crate::modules::lsp::env::server_env_overlay().iter())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(home) = dirs::home_dir() {
        cmd.current_dir(home);
    }
    // The service outlives this window. It must not carry one pane's identity.
    let overlay = crate::modules::lsp::env::server_env_overlay();
    for name in std::env::vars_os()
        .map(|(name, _)| name)
        .chain(overlay.keys().map(Into::into))
        .filter(|name| name.to_string_lossy().starts_with("TERAX_"))
    {
        cmd.env_remove(name);
    }
    let output = capture::run(
        &mut cmd,
        limit,
        capture::Limits {
            stdout: 4096,
            stderr: 4096,
            stop_on_stdout_cap: false,
        },
    )
    .map_err(|_| failed())?;
    if output.exit_code == Some(0) && !output.timed_out {
        return Ok(());
    }
    // Codex's own words may carry paths, so they stay in the log's exit code only.
    log::warn!("Codex service start failed ({:?})", output.exit_code);
    Err(failed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(body: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codex");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, path)
    }

    #[test]
    fn asks_codex_to_start_its_service() {
        let (dir, path) = script(r#"echo "$@" > "$(dirname "$0")/args""#);
        start_with(&path, LIMIT).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("args")).unwrap(),
            "app-server daemon start\n"
        );
    }

    #[test]
    fn a_failed_or_hanging_start_says_what_to_do() {
        for (body, limit) in [
            ("echo /secret/path >&2; exit 1", LIMIT),
            ("exec sleep 20", Duration::from_millis(300)),
        ] {
            let (_dir, path) = script(body);
            let began = std::time::Instant::now();
            let e = start_with(&path, limit).unwrap_err();
            assert_eq!(e.code, Code::ConnectorDown);
            assert!(e.message.contains("Open Codex") && !e.message.contains("secret"));
            assert!(began.elapsed() < Duration::from_secs(10));
        }
    }
}
