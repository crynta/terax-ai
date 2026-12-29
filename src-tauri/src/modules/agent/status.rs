//! One setup state for both settings and alerts. No sign-in prompts or auth-file reads.
use super::*;

#[derive(Serialize, specta::Type, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SetupState {
    NotInstalled,
    TooOld,
    NotSignedIn,
    Ready,
    NeedsUpdate,
    SetUp,
    Changed,
    NeedsSession,
    Unavailable,
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub state: SetupState,
    pub reason: String,
    pub action: String,
    pub can_apply: bool,
    pub sessions: Vec<OpenSession>,
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenSession {
    pub pty_id: Option<u32>,
    pub tab_id: Option<u32>,
    pub title: String,
    pub cwd: Option<String>,
    /// A known session gets an exact resume command. An unresolved identity gets
    /// the provider picker command, never an id guessed from a display title.
    pub command: String,
    pub exact: bool,
}

pub(super) enum Availability {
    Missing,
    Old,
    Ready,
    Unknown,
}

pub(super) fn version(agent: &str, output: &str) -> Availability {
    let minimum = if agent == "claude" {
        [2, 1, 351]
    } else {
        [0, 178, 0]
    };
    let found = output.split_whitespace().find_map(|s| {
        let values = s
            .split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        <[u32; 3]>::try_from(values).ok()
    });
    match found {
        Some(v) if v >= minimum => Availability::Ready,
        Some(_) => Availability::Old,
        None => Availability::Unknown,
    }
}

pub(super) fn availability(agent: &str) -> Availability {
    let Some(binary) = crate::modules::lsp::env::resolve_new_binary(agent) else {
        return Availability::Missing;
    };
    ask(agent, &binary)
}

/// The programs that were new enough, and when they were last changed. The
/// setup looks again at every focus of the window, and each start of an agent
/// loads all of it. The shim of a version manager stays the same when the
/// program behind it changes, so an answer holds for a minute only.
static READY: std::sync::Mutex<Vec<(Program, std::time::Instant)>> = std::sync::Mutex::new(vec![]);
const READY_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// Claude and Codex may both be a link to one shim, so the name belongs to it.
type Program = (String, std::path::PathBuf, std::time::SystemTime);

fn ask(agent: &str, binary: &std::path::Path) -> Availability {
    let file = std::fs::canonicalize(binary).ok().and_then(|path| {
        let changed = path.metadata().and_then(|meta| meta.modified()).ok()?;
        Some((agent.to_owned(), path, changed))
    });
    let ready = || READY.lock().unwrap_or_else(|e| e.into_inner());
    let known = |file: &Program| {
        ready()
            .iter()
            .any(|(ready, at)| ready == file && at.elapsed() < READY_FOR)
    };
    if file.as_ref().is_some_and(known) {
        return Availability::Ready;
    }
    let found = start(agent, binary);
    if let (Availability::Ready, Some(file)) = (&found, file) {
        let mut ready = ready();
        ready.retain(|((agent, path, _), _)| (agent, path) != (&file.0, &file.1));
        ready.push((file, std::time::Instant::now()));
    }
    found
}

fn start(agent: &str, binary: &std::path::Path) -> Availability {
    let started = std::time::Instant::now();
    match probe(agent, binary, true) {
        // The shims of Volta, mise and asdf find the real program through HOME.
        Availability::Unknown if started.elapsed() < FIRST_START => probe(agent, binary, false),
        found => found,
    }
}

/// macOS checks all 300 MB of a new program at its first start, which takes
/// three seconds on a fast Mac.
const FIRST_START: std::time::Duration = std::time::Duration::from_secs(20);

fn probe(agent: &str, binary: &std::path::Path, own_home: bool) -> Availability {
    // --version is noninteractive. Isolate any CLI startup housekeeping from
    // the person's configs; no provider credentials or hooks are needed.
    let Ok(home) = tempfile::tempdir() else {
        return Availability::Unknown;
    };
    let mut cmd = std::process::Command::new(binary);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .arg("--version")
        .current_dir(home.path())
        .envs(crate::modules::lsp::env::server_env_overlay().iter())
        .env("CODEX_HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", home.path());
    if own_home {
        cmd.env("HOME", home.path()).env("USERPROFILE", home.path());
    }
    let result = crate::modules::proc::capture::run(
        &mut cmd,
        FIRST_START,
        crate::modules::proc::capture::Limits {
            stdout: 4096,
            stderr: 1024,
            stop_on_stdout_cap: true,
        },
    );
    match result {
        Ok(out) if out.exit_code == Some(0) && !out.timed_out => {
            version(agent, &String::from_utf8_lossy(&out.stdout))
        }
        Ok(out) => {
            log::warn!(
                "agent setup: {agent} --version failed, exit {:?}, timed out {}",
                out.exit_code,
                out.timed_out
            );
            Availability::Unknown
        }
        Err(error) => {
            log::warn!("agent setup: {agent} --version did not start: {error}");
            Availability::Unknown
        }
    }
}

pub(super) fn classify(
    availability: Availability,
    signed_in: Option<bool>,
    installed: bool,
    edits: bool,
    older: usize,
    sessions: Vec<OpenSession>,
) -> SetupStatus {
    let (state,reason,action,can_apply)=match availability {
        Availability::Missing => (SetupState::NotInstalled,"Install the agent CLI, then retry setup.","Install",false),
        Availability::Old => (SetupState::TooOld,"Update the agent CLI to a supported version, then retry.","Update",false),
        Availability::Unknown => (SetupState::Unavailable,"The agent did not report its version. Make sure its command runs, then retry.","Retry",false),
        Availability::Ready if signed_in == Some(false) => (SetupState::NotSignedIn,"Sign in using the agent CLI, then retry setup.","Retry",false),
        Availability::Ready if edits && (older > 0 || installed) => {
            if older > 0 { (SetupState::NeedsUpdate,"Replace older Terax integration entries in one review.","Review update",true) }
            else { (SetupState::Changed,"The installation differs from the last setup. Review the proposed repair; custom entries are preserved.","Review changes",true) }
        },
        Availability::Ready if !installed => (SetupState::Ready,"Set up alerts and the seven coordination tools together.","Set up",true),
        Availability::Ready if !sessions.is_empty() => (SetupState::NeedsSession,"Setup is saved. The sessions below started before this change; follow their restart steps to load the tools.","Review setup",true),
        Availability::Ready => (SetupState::SetUp,"Alerts and coordination are set up for new sessions.","Review setup",true),
    };
    SetupStatus {
        state,
        reason: reason.into(),
        action: action.into(),
        can_apply,
        sessions,
    }
}

pub(super) fn sessions(app: &tauri::AppHandle, provider: &str, since: u64) -> Vec<OpenSession> {
    let mut rows = crate::modules::agent_state::update_window(app, "main", |model| {
        let rows = session_rows(model.session_panes(), provider, since);
        (terax_state::agents::Update::default(), rows)
    });
    if provider == "claude" {
        if let Ok(path) = config_path(provider) {
            if let Some(home) = path.parent() {
                for (id, cwd, name, started) in crate::modules::found::claude_restart_sessions(home)
                {
                    if started > 0 && started as u64 > since {
                        continue;
                    }
                    // A known pane and its service record describe one session.
                    rows.retain(|row| row.command != format!("claude --resume {id}"));
                    rows.push(background_session(&id, cwd, name));
                }
            }
        }
    }
    rows
}

fn session_rows<'a>(
    panes: impl IntoIterator<
        Item = (
            &'a terax_state::agents::reducer::Agent,
            Option<u32>,
            Option<&'a str>,
        ),
    >,
    provider: &str,
    since: u64,
) -> Vec<OpenSession> {
    panes
        .into_iter()
        .filter(|(agent, _, _)| {
            agent.agent.eq_ignore_ascii_case(provider) && agent.started_at <= since
        })
        .map(|(agent, tab, title)| {
            let id = agent
                .session_id
                .as_deref()
                .filter(|s| terax_orchestrator::valid_thread_id(s));
            let base = if provider == "claude" {
                "claude --resume"
            } else {
                "codex resume"
            };
            OpenSession {
                pty_id: Some(agent.pty_id),
                tab_id: tab,
                title: title
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{} in terminal {}", provider, agent.pty_id)),
                cwd: agent.cwd.clone(),
                command: id.map_or_else(|| base.into(), |id| format!("{base} {id}")),
                exact: id.is_some(),
            }
        })
        .collect()
}

// Windows PowerShell 5 does not know `&&`.
const THEN: &str = if cfg!(windows) { ";" } else { " &&" };

fn background_session(id: &str, cwd: String, name: Option<String>) -> OpenSession {
    OpenSession {
        pty_id: None,
        tab_id: None,
        title: name.unwrap_or_else(|| format!("Claude {}", &id[..8])),
        cwd: Some(cwd),
        exact: true,
        command: format!("claude stop {}{THEN} claude --resume {id}", &id[..8]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn states_have_a_reason_and_a_resolving_action() {
        let cases = [
            (
                Availability::Missing,
                None,
                false,
                false,
                0,
                SetupState::NotInstalled,
            ),
            (Availability::Old, None, false, false, 0, SetupState::TooOld),
            (
                Availability::Ready,
                Some(false),
                false,
                false,
                0,
                SetupState::NotSignedIn,
            ),
            (Availability::Ready, None, false, true, 0, SetupState::Ready),
            (
                Availability::Ready,
                None,
                false,
                true,
                3,
                SetupState::NeedsUpdate,
            ),
            (Availability::Ready, None, true, false, 0, SetupState::SetUp),
            (
                Availability::Ready,
                None,
                true,
                true,
                0,
                SetupState::Changed,
            ),
        ];
        for (a, auth, installed, edits, old, state) in cases {
            let s = classify(a, auth, installed, edits, old, vec![]);
            assert_eq!(s.state, state);
            assert!(!s.reason.is_empty() && !s.action.is_empty());
        }
        assert!(matches!(
            version("claude", "2.1.351 (Claude Code)"),
            Availability::Ready
        ));
        let older = version("claude", "2.1.334 (Claude Code)");
        let status = classify(older, None, true, true, 1, vec![]);
        assert_eq!(status.state, SetupState::TooOld);
        assert!(!status.can_apply);
        assert!(matches!(
            version("codex", "codex-cli 0.177.0"),
            Availability::Old
        ));
        assert!(matches!(version("codex", "unknown"), Availability::Unknown));
    }
    #[test]
    fn sessions_filter_provider_and_start_time_and_never_guess_ids() {
        use terax_state::agents::reducer::{reduce_agent, ModelEvent, SignalKind};
        let make = |name, at| {
            let mut agent = None;
            reduce_agent(
                &mut agent,
                ModelEvent::Signal {
                    id: 7,
                    kind: SignalKind::Started,
                    agent: Some(name),
                    at,
                },
            );
            agent.unwrap()
        };
        let mut old = make("claude", 10);
        old.session_id = Some("12345678-1234-1234-1234-123456789abc".into());
        old.cwd = Some("/fixture/project".into());
        let new = make("claude", 30);
        let codex = make("codex", 10);
        let rows = session_rows(
            [
                (&old, Some(4), Some("Session")),
                (&new, None, None),
                (&codex, None, None),
            ],
            "claude",
            20,
        );
        assert_eq!(rows.len(), 1);
        assert!(rows[0].exact);
        assert_eq!(
            rows[0].command,
            "claude --resume 12345678-1234-1234-1234-123456789abc"
        );
        assert_eq!(rows[0].tab_id, Some(4));
        assert_eq!(
            classify(Availability::Ready, None, true, false, 0, rows).state,
            SetupState::NeedsSession
        );
        old.session_id = Some("$(echo unsafe)".into());
        let rows = session_rows(
            [(&old, None, Some("12345678-1234-1234-1234-123456789abc"))],
            "claude",
            20,
        );
        assert!(!rows[0].exact);
        assert_eq!(rows[0].command, "claude --resume");
        assert_eq!(
            session_rows([(&codex, None, None)], "codex", 20)[0].command,
            "codex resume"
        );
    }

    #[test]
    fn background_restart_stops_before_resuming_the_same_conversation() {
        let id = "16916916-9169-4169-8169-169169169169";
        let row = background_session(id, "/fixture".into(), Some("Synthetic".into()));
        assert_eq!(
            row.command,
            if cfg!(windows) {
                format!("claude stop 16916916; claude --resume {id}")
            } else {
                format!("claude stop 16916916 && claude --resume {id}")
            }
        );
        assert_eq!(row.pty_id, None);
    }

    #[test]
    #[cfg(unix)]
    fn version_probe_captures_output_in_an_isolated_home() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let cli = root.path().join("agent");
        std::fs::write(&cli, "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\n[ \"$HOME\" = \"$CODEX_HOME\" ] || exit 2\n[ \"$HOME\" = \"$CLAUDE_CONFIG_DIR\" ] || exit 3\n[ -z \"$(ls -A \"$HOME\")\" ] || exit 4\necho 'codex-cli 0.178.0'\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(probe("codex", &cli, true), Availability::Ready));
        assert!(matches!(probe("codex", &cli, false), Availability::Unknown));
    }

    #[test]
    #[cfg(unix)]
    fn a_shim_that_needs_the_real_home_still_tells_its_version() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let shim = root.path().join("claude");
        std::fs::write(&shim, "#!/bin/sh\n[ \"$HOME\" = \"$CLAUDE_CONFIG_DIR\" ] && exit 1\n[ -z \"$(ls -A \"$CLAUDE_CONFIG_DIR\")\" ] || exit 2\necho '2.1.358 (Claude Code)'\n").unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(ask("claude", &shim), Availability::Ready));
    }

    #[test]
    #[cfg(unix)]
    fn a_good_version_is_asked_again_only_after_the_program_changed() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let shim = root.path().join("shim");
        let write = |version: &str, at: u64| {
            let count = root.path().join("starts");
            let text = format!(
                "#!/bin/sh\necho >> '{}'\necho '{version}'\n",
                count.display()
            );
            std::fs::write(&shim, text).unwrap();
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(at);
            let file = std::fs::File::options().write(true).open(&shim).unwrap();
            file.set_modified(time).unwrap();
        };
        let starts = || {
            std::fs::read_to_string(root.path().join("starts"))
                .map_or(0, |text| text.lines().count())
        };
        write("2.1.358", 1_000);
        assert!(matches!(ask("claude", &shim), Availability::Ready));
        assert!(matches!(ask("claude", &shim), Availability::Ready));
        assert_eq!(starts(), 1);
        // The same file under the other name is another question.
        assert!(matches!(ask("codex", &shim), Availability::Ready));
        assert_eq!(starts(), 2);
        write("2.1.300", 2_000);
        assert!(matches!(ask("claude", &shim), Availability::Old));
        assert!(matches!(ask("claude", &shim), Availability::Old));
        assert_eq!(starts(), 4);

        write("2.1.358", 3_000);
        assert!(matches!(ask("claude", &shim), Availability::Ready));
        let path = std::fs::canonicalize(&shim).unwrap();
        let long_ago = std::time::Instant::now().checked_sub(READY_FOR).unwrap();
        for ((_, file, _), at) in READY.lock().unwrap().iter_mut() {
            if *file == path {
                *at = long_ago;
            }
        }
        assert!(matches!(ask("claude", &shim), Availability::Ready));
        assert_eq!(starts(), 6);
    }

    /// What npm puts on the PATH on Windows: a script for sh and one for cmd.
    #[test]
    #[cfg(windows)]
    fn an_agent_from_npm_tells_its_version_on_windows() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("codex"), "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::write(
            root.path().join("codex.cmd"),
            "@echo off\r\nif not \"%1\"==\"--version\" exit /b 1\r\necho codex-cli 0.180.0\r\n",
        )
        .unwrap();
        let found = which::which_in("codex", Some(root.path()), root.path()).unwrap();
        assert!(matches!(ask("codex", &found), Availability::Ready));
    }
}
