use super::{main_app, terminal_leaf, PtyState, Workspace, WorkspaceEnv, WorkspaceService};
use tauri::{Manager, Webview};

#[cfg(any(windows, test))]
const TIMEOUT: &str = "WSL drive lookup timed out. Drop the files again.";
const INVALID: &str = "Could not locate this drive in WSL. Drop its Linux path instead.";

fn owns_leaf(model: &Workspace, tab: u32, leaf: u32, distro: &str) -> bool {
    let Some((_, meta)) = terminal_leaf(model, tab, leaf) else {
        return false;
    };
    model.is_tab_visible(tab)
        && matches!(&meta.env, WorkspaceEnv::Wsl { distro: name } if name == distro)
}

fn resolve(
    drives: &[String],
    current: impl Fn() -> Result<(), String>,
    mut lookup: impl FnMut(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    if drives.is_empty()
        || drives.len() > 26
        || drives.iter().enumerate().any(|(i, drive)| {
            drive.len() != 1
                || !drive.as_bytes()[0].is_ascii_uppercase()
                || drives[..i].contains(drive)
        })
    {
        return Err(INVALID.into());
    }
    let mut roots = Vec::with_capacity(drives.len());
    for drive in drives {
        current()?;
        let root = lookup(drive)?;
        if roots.contains(&root) {
            return Err(INVALID.into());
        }
        roots.push(root);
    }
    current()?;
    Ok(roots)
}

#[cfg(any(windows, test))]
fn parse_root(bytes: &[u8]) -> Result<String, String> {
    let value = std::str::from_utf8(bytes)
        .ok()
        .and_then(|line| line.strip_suffix('\n'))
        .ok_or(INVALID)?;
    let value = value.strip_suffix('\r').unwrap_or(value);
    let path = value.strip_suffix('/').unwrap_or(value);
    if !path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path[1..].split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(INVALID.into());
    }
    Ok(path.to_owned())
}

#[cfg(windows)]
fn mount(distro: &str, drive: &str, deadline: std::time::Instant) -> Result<String, String> {
    use crate::modules::proc::{capture, hide_console};
    use std::process::{Command, Stdio};

    crate::modules::workspace::validate_wsl_distro_name(distro)?;
    if distro.starts_with('-') || distro.trim() != distro {
        return Err(INVALID.into());
    }
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or(INVALID)?;
    let system = root.join("System32");
    let mut command = Command::new(system.join("wsl.exe"));
    command
        .env_clear()
        .env("SystemRoot", &root)
        .env("WINDIR", &root)
        .current_dir(system)
        .args([
            "--distribution",
            distro,
            "--cd",
            "/",
            "--exec",
            "/usr/bin/wslpath",
            "-a",
            "-u",
        ])
        .arg(format!("{drive}:\\"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut command);
    let timeout = remaining(deadline)?;
    let result = capture::run(
        &mut command,
        timeout,
        capture::Limits {
            stdout: 4096,
            stderr: 4096,
            stop_on_stdout_cap: true,
        },
    )
    .map_err(|_| INVALID)?;
    mount_root(&result)
}

#[cfg(any(windows, test))]
fn remaining(deadline: std::time::Instant) -> Result<std::time::Duration, &'static str> {
    let time = deadline.saturating_duration_since(std::time::Instant::now());
    (!time.is_zero()).then_some(time).ok_or(TIMEOUT)
}

#[cfg(any(windows, test))]
fn mount_root(result: &crate::modules::proc::capture::Captured) -> Result<String, String> {
    if result.timed_out {
        return Err(TIMEOUT.into());
    }
    if result.exit_code != Some(0)
        || result.stdout_truncated
        || result.stderr_truncated
        || !result.stderr.is_empty()
    {
        return Err(INVALID.into());
    }
    parse_root(&result.stdout)
}

#[cfg(not(windows))]
fn mount(_: &str, _: &str, _: std::time::Instant) -> Result<String, String> {
    Err("WSL file drops require Windows.".into())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn terminal_drive_roots(
    webview: Webview,
    tab_id: u32,
    leaf_id: u32,
    pty_id: u32,
    distro: String,
    drives: Vec<String>,
) -> Result<Vec<String>, String> {
    let app = main_app(&webview)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    super::fs::blocking(move || {
        let current = || {
            let active = app
                .state::<WorkspaceService>()
                .with_session(|s| Ok(owns_leaf(&s.model, tab_id, leaf_id, &distro)))?;
            if !active || app.state::<PtyState>().pane_pty("main", leaf_id) != Some(pty_id) {
                return Err("The drop target changed. Drop the files again.".to_owned());
            }
            Ok(())
        };
        resolve(&drives, current, |drive| mount(&distro, drive, deadline))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use terax_state::workspace::persistence::{boot_workspace, BootOptions};
    use terax_state::workspace::{pane::SplitDir, OpenTab, TabKind, WorkspaceCommand};

    #[test]
    fn only_a_leaf_in_a_visible_wsl_card_can_resolve_a_drive() {
        let mut model = Workspace::new();
        boot_workspace(
            &mut model,
            BootOptions {
                explicit_launch_dir: None,
                launch_dir: None,
                home: Some("/home/test".into()),
                restored_home: None,
                default_env: WorkspaceEnv::Wsl {
                    distro: "Demo".into(),
                },
                now: 1.0,
            },
        )
        .unwrap();
        let space = &model.spaces()[0];
        let tab = space.active_tab_id.unwrap();
        let TabKind::Terminal(terminal) = &space.tabs[0].kind else {
            panic!()
        };
        let leaf = terminal.active_leaf_id;
        assert!(owns_leaf(&model, tab, leaf, "Demo"));
        assert!(!owns_leaf(&model, tab, leaf, "Other"));
        assert!(!owns_leaf(&model, tab, leaf + 1, "Demo"));
        assert!(!owns_leaf(&model, tab + 1, leaf, "Demo"));
        let id = space.meta.id.clone();
        let other = model
            .apply(
                WorkspaceCommand::SplitCard {
                    tab_id: tab,
                    direction: SplitDir::Row,
                    cwd: None,
                },
                2.0,
            )
            .unwrap()
            .unwrap();
        assert_eq!(model.spaces()[0].active_tab_id, Some(other));
        assert!(owns_leaf(&model, tab, leaf, "Demo"));
        model
            .apply(
                WorkspaceCommand::OpenInCard {
                    tab_id: tab,
                    tab: OpenTab::Terminal {
                        cwd: None,
                        blocks: false,
                        private: false,
                    },
                },
                3.0,
            )
            .unwrap();
        assert!(!owns_leaf(&model, tab, leaf, "Demo"));
        model
            .apply(WorkspaceCommand::FocusTab { tab_id: tab }, 4.0)
            .unwrap();
        assert!(owns_leaf(&model, tab, leaf, "Demo"));
        model
            .switch_environment(&id, WorkspaceEnv::Local, "/local".into(), 5.0)
            .unwrap();
        assert!(!owns_leaf(&model, tab, leaf, "Demo"));
    }

    #[test]
    fn report_timeouts_even_if_wsl_printed_a_mount() {
        use crate::modules::proc::capture::Captured;

        assert_eq!(remaining(std::time::Instant::now()), Err(TIMEOUT));
        let mut result = Captured {
            timed_out: true,
            stdout: b"/mnt/c\n".to_vec(),
            ..Default::default()
        };
        assert_eq!(mount_root(&result).unwrap_err(), TIMEOUT);
        result.timed_out = false;
        assert_eq!(mount_root(&result).unwrap_err(), INVALID);
        result.exit_code = Some(0);
        assert_eq!(mount_root(&result).unwrap(), "/mnt/c");
    }

    #[test]
    fn refuse_ambiguous_output_and_incomplete_batches() {
        assert_eq!(
            parse_root(b"/media/Windows C/\r\n").unwrap(),
            "/media/Windows C"
        );
        assert_eq!(
            parse_root("/disques/été\n".as_bytes()).unwrap(),
            "/disques/été"
        );
        for bad in [
            "",
            "/",
            "/tmp",
            "C:\\\n",
            "mnt/c\n",
            "/data//c\n",
            "/a/../c\n",
            "/data/c\nnoise\n",
            "//server/vol\n",
            "/mount/\x1b/c\n",
        ] {
            assert!(parse_root(bad.as_bytes()).is_err(), "{bad:?}");
        }
        assert!(parse_root(b"/drive/\xff\n").is_err());
        for bad in ["", "c", "C:", "C:/file", "?", "12", "é", "C\n"] {
            assert!(resolve(&["D".into(), bad.into()], || Ok(()), |_| panic!()).is_err());
        }
        assert!(resolve(&["C".into(), "C".into()], || Ok(()), |_| panic!()).is_err());
    }

    #[test]
    fn a_changed_target_during_translation_discards_every_path() {
        use std::cell::Cell;
        let live = Cell::new(true);
        let result = resolve(
            &["C".into(), "D".into()],
            || live.get().then_some(()).ok_or_else(|| "changed".to_owned()),
            |letter| {
                assert_eq!(letter, "C");
                live.set(false);
                Ok("/drives/c".into())
            },
        );
        assert_eq!(result.unwrap_err(), "changed");
    }
}
