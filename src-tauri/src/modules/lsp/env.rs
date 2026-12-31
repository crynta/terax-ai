//! GUI-launched apps get a bare PATH on macOS, and servers like
//! typescript-language-server need the user's PATH themselves to find
//! `node`. Capture the login shell env once, reuse for detect and spawn.
//! What it does not know is looked up in the PATH of an interactive shell:
//! many installers write only to `.zshrc` or `.bashrc`.

use std::collections::HashMap;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[cfg(unix)]
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(10);
/// Two rows that miss a program at the same moment ask one shell.
const AGAIN: Duration = Duration::from_secs(2);
/// Tabs restored together share one shell, a later one sees edited files.
const TERMINAL_AGE: Duration = Duration::from_secs(30);

type Env = Arc<HashMap<String, String>>;
static ENV: Mutex<Option<Env>> = Mutex::new(None);

/// Empty on Windows (full user env is inherited there) or if capture failed.
pub fn server_env_overlay() -> Env {
    ENV.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(|| Arc::new(login_env()))
        .clone()
}

#[cfg(windows)]
fn login_env() -> HashMap<String, String> {
    HashMap::new()
}

#[cfg(unix)]
fn login_env() -> HashMap<String, String> {
    capture(&shell(), &["-l", "-c"], |_| {}).unwrap_or_else(|| {
        log::warn!("lsp: login shell env capture failed, using process env");
        HashMap::new()
    })
}

/// What a program gets when the person starts it by hand in a new terminal: also
/// what only an interactive shell sets. For sessions they open in a pane, never
/// for programs Terax runs by itself. Empty on Windows, where it is inherited.
pub fn terminal_env() -> Env {
    static LAST: Mutex<Option<(Instant, Env)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, env)) = &*last {
        if at.elapsed() < TERMINAL_AGE {
            return env.clone();
        }
    }
    let env = Arc::new(read_terminal_env());
    *last = Some((Instant::now(), env.clone()));
    env
}

#[cfg(windows)]
fn read_terminal_env() -> HashMap<String, String> {
    HashMap::new()
}

#[cfg(unix)]
fn read_terminal_env() -> HashMap<String, String> {
    let read = |flags: &[&str]| {
        capture(&shell(), flags, |cmd| {
            for (key, value) in crate::modules::workspace::appimage_env_overrides() {
                match value {
                    Some(value) => cmd.env(key, value),
                    None => cmd.env_remove(key),
                };
            }
        })
    };
    // Something in the interactive files can hang without a terminal.
    let mut env = read(&["-l", "-i", "-c"])
        .or_else(|| read(&["-l", "-c"]))
        .unwrap_or_default();
    env.retain(|key, _| !belongs_to_the_shell(key));
    env
}

/// True for that one shell without a terminal, wrong for a program in a pane.
#[cfg(unix)]
fn belongs_to_the_shell(key: &str) -> bool {
    matches!(
        key,
        "PWD" | "OLDPWD" | "SHLVL" | "_" | "TTY" | "GPG_TTY" | "TERM" | "COLUMNS" | "LINES"
    ) || key.starts_with("TERAX_")
}

pub fn resolve_binary(command: &str) -> Option<PathBuf> {
    resolve(command, Duration::MAX)
}

/// A launcher already on PATH can still need a newly installed interpreter.
/// The refreshed PATH belongs to language servers and their children.
pub(super) fn resolve_server(command: &str, recheck: bool) -> Option<(PathBuf, Option<String>)> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    if let Some(path) = server_path(recheck) {
        let binary = find_in(command, Some(&path))?;
        return Some((binary, Some(path)));
    }
    resolve_binary(command).map(|binary| (binary, None))
}

fn server_path(recheck: bool) -> Option<String> {
    // Share manual checks even when the first one follows an automatic miss.
    static LAST: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if recheck && last.as_ref().is_none_or(|(at, _)| at.elapsed() >= AGAIN) {
        let path = wider_path()
            .map(|path| join(&path, &search_path().unwrap_or_default()))
            .or_else(|| last.take()?.1);
        *last = Some((Instant::now(), path));
    }
    last.as_ref()?.1.clone()
}

pub(super) fn apply_server_path(env: &mut HashMap<String, String>, path: Option<String>) {
    if let Some(path) = path {
        if cfg!(windows) && env.keys().any(|key| key.eq_ignore_ascii_case("PATH")) {
            return;
        }
        env.entry("PATH".into()).or_insert(path);
    }
}

/// Also finds what was installed since Terax opened.
pub fn resolve_new_binary(command: &str) -> Option<PathBuf> {
    resolve(command, AGAIN)
}

fn resolve(command: &str, fresh: Duration) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    find(command).or_else(|| {
        look_further(fresh);
        find(command)
    })
}

fn find(command: &str) -> Option<PathBuf> {
    find_in(command, search_path().as_deref())
}

fn search_path() -> Option<String> {
    server_env_overlay()
        .get("PATH")
        .cloned()
        .or_else(|| std::env::var("PATH").ok())
}

fn find_in(command: &str, path: Option<&str>) -> Option<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    which::which_in(command, path, cwd).ok()
}

/// Adds the folders only an interactive shell knows, unless that was done less
/// than `fresh` ago. Only its PATH is taken: other variables of an interactive
/// shell, such as keys, are not for programs that Terax starts.
fn look_further(fresh: Duration) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if last.is_some_and(|at| at.elapsed() < fresh) {
        return;
    }
    if let Some(path) = wider_path() {
        let known = server_env_overlay();
        let current = known
            .get("PATH")
            .cloned()
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();
        let joined = join(&path, &current);
        if joined != current {
            let mut env = HashMap::clone(&known);
            env.insert("PATH".into(), joined);
            *ENV.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(env));
        }
    }
    *last = Some(Instant::now());
}

/// `first`, then the folders only `second` has.
fn join(first: &str, second: &str) -> String {
    let mut folders: Vec<PathBuf> = vec![];
    for folder in std::env::split_paths(first).chain(std::env::split_paths(second)) {
        if !folder.as_os_str().is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders)
        .ok()
        .and_then(|path| path.into_string().ok())
        .unwrap_or_else(|| second.into())
}

#[cfg(unix)]
fn shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|shell| !shell.is_empty())
        .map_or_else(|| "/bin/sh".into(), PathBuf::from)
}

#[cfg(unix)]
fn wider_path() -> Option<String> {
    let path = capture(&shell(), &["-l", "-i", "-c"], |_| {})?.remove("PATH");
    if path.is_none() {
        log::warn!("lsp: the interactive shell has no PATH");
    }
    path
}

/// An installer changes the PATH of the user in the registry, not here.
#[cfg(windows)]
fn wider_path() -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };
    fn read(root: HKEY, key: &str) -> Option<String> {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (key, name) = (wide(key), wide("Path"));
        let mut buffer = vec![0u16; 32 * 1024];
        let mut bytes = (buffer.len() * 2) as u32;
        // REG_SZ also accepts expanded values. Asking for REG_EXPAND_SZ requires RRF_NOEXPAND.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != 0 {
            return None;
        }
        buffer.truncate(bytes as usize / 2);
        Some(
            String::from_utf16_lossy(&buffer)
                .trim_end_matches('\0')
                .to_owned(),
        )
    }
    let machine = read(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    );
    let user = read(HKEY_CURRENT_USER, "Environment");
    match (machine, user) {
        (Some(machine), Some(user)) => Some(join(&machine, &user)),
        (one, other) => one.or(other),
    }
}

/// The environment a shell ends up with. It runs in a session of its own, so an
/// interactive one can neither take the terminal nor wait for it.
#[cfg(unix)]
fn capture(
    shell: &Path,
    flags: &[&str],
    prepare: impl FnOnce(&mut std::process::Command),
) -> Option<HashMap<String, String>> {
    use shared_child::SharedChild;
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    // The files a shell reads may print, before the list and after it.
    const MARK: &str = "__TERAX_ENV__";
    // A login bash leaves this file out, a terminal of ours reads it.
    let bash = flags.contains(&"-i") && shell.file_name().is_some_and(|name| name == "bash");
    let first = if bash {
        "[ -r ~/.bashrc ] && . ~/.bashrc; "
    } else {
        ""
    };
    let mut cmd = Command::new(shell);
    cmd.args(flags)
        .arg(format!(
            "{first}printf %s {MARK}; /usr/bin/env -0; printf %s {MARK}"
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    prepare(&mut cmd);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }

    let child = Arc::new(SharedChild::spawn(&mut cmd).ok()?);
    let mut stdout = child.take_stdout()?;
    let (tx, rx) = mpsc::channel();
    let shell = Arc::clone(&child);
    std::thread::Builder::new()
        .name("terax-lsp-env-capture".into())
        .spawn(move || {
            // Something started by those files can hold the pipe open, so the
            // second mark ends the list and not the end of the output.
            let mark = MARK.as_bytes();
            let mut buf = Vec::with_capacity(8 * 1024);
            let mut chunk = [0u8; 4096];
            let end = loop {
                let start = find_bytes(&buf, mark).map(|at| at + mark.len());
                if let Some(start) = start {
                    if let Some(end) = find_bytes(&buf[start..], mark) {
                        break Some(buf[start..start + end].to_vec());
                    }
                }
                match stdout.read(&mut chunk) {
                    Ok(0) | Err(_) => break None,
                    Ok(read) => buf.extend_from_slice(&chunk[..read]),
                }
            };
            let _ = tx.send(end);
            let _ = shell.wait();
        })
        .ok()?;

    let Ok(bytes) = rx.recv_timeout(CAPTURE_TIMEOUT) else {
        log::warn!("lsp: shell env capture timed out after {CAPTURE_TIMEOUT:?}");
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
        return None;
    };

    let env: HashMap<String, String> = bytes?
        .split(|&b| b == 0)
        .filter_map(|chunk| {
            let (k, v) = std::str::from_utf8(chunk).ok()?.split_once('=')?;
            (!k.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect();
    (!env.is_empty()).then_some(env)
}

#[cfg(unix)]
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_keep_their_order_and_appear_once() {
        let path = |folders: &[&str]| {
            std::env::join_paths(folders)
                .unwrap()
                .into_string()
                .unwrap()
        };
        assert_eq!(
            join(&path(&["/c", "/a"]), &path(&["/a", "/b", "/c"])),
            path(&["/c", "/a", "/b"])
        );
        assert_eq!(join("", &path(&["/a"])), path(&["/a"]));
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_windows_path_outside_the_process_environment() {
        assert!(wider_path().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_binary_finds_sh() {
        let p = resolve_binary("sh").expect("sh must resolve");
        assert!(p.is_absolute());
    }

    #[test]
    fn a_server_can_override_its_search_path() {
        let key = if cfg!(windows) { "Path" } else { "PATH" };
        let mut env = HashMap::from([(key.to_owned(), "custom".to_owned())]);
        apply_server_path(&mut env, Some("detected".into()));
        assert_eq!(env[key], "custom");
        assert_eq!(env.len(), 1);
    }

    #[test]
    fn resolve_binary_rejects_empty_and_missing() {
        assert!(resolve_binary("").is_none());
        assert!(resolve_binary("   ").is_none());
        assert!(resolve_binary("terax-definitely-not-a-real-binary").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_path_set_only_for_interactive_shells_is_found_through_noise_and_stray_children() {
        for (shell, file) in [
            ("/bin/zsh", ".zshrc"),
            ("/bin/bash", ".bash_profile"),
            ("/bin/bash", ".bashrc"),
        ] {
            if !Path::new(shell).exists() {
                continue;
            }
            let home = tempfile::tempdir().unwrap();
            // Ubuntu's .bashrc stops like this in a shell that is not interactive.
            std::fs::write(
                home.path().join(file),
                "case $- in *i*) ;; *) return;; esac\necho 'Welcome back'\nsleep 30 &\nexport PATH=\"$HOME/.local/bin:$PATH\" SECRET=1\n",
            )
            .unwrap();
            let at_home = |cmd: &mut std::process::Command| {
                cmd.env("HOME", home.path()).env_remove("ZDOTDIR");
            };
            let bin = home.path().join(".local/bin");
            let has = |env: &HashMap<String, String>| {
                std::env::split_paths(&env["PATH"]).any(|folder| folder == bin)
            };
            let started = Instant::now();
            assert!(!has(
                &capture(Path::new(shell), &["-l", "-c"], at_home).unwrap()
            ));
            assert!(has(&capture(
                Path::new(shell),
                &["-l", "-i", "-c"],
                at_home
            )
            .unwrap()));
            assert!(started.elapsed() < Duration::from_secs(8), "{shell}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_session_in_a_pane_keeps_its_own_terminal() {
        for key in ["PWD", "SHLVL", "GPG_TTY", "TERM", "TERAX_PANE_ID"] {
            assert!(belongs_to_the_shell(key), "{key}");
        }
        for key in ["PATH", "JAVA_HOME", "NVM_DIR", "LANG", "TERM_PROGRAM_THEME"] {
            assert!(!belongs_to_the_shell(key), "{key}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_that_fails_is_no_environment() {
        let missing = Path::new("/nowhere/shell");
        assert!(capture(missing, &["-l", "-c"], |_| {}).is_none());
        assert!(capture(Path::new("/usr/bin/true"), &["-l", "-c"], |_| {}).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn recheck_picks_up_an_installed_directory_without_refreshing_every_row() {
        use super::super::{resolve_server_path, LspState};
        use serde_json::json;
        use std::{fs, os::unix::fs::PermissionsExt, process::Command};

        // Use a child so neither PATH nor process-wide caches touch other tests.
        const CHILD: &str = "TERAX_TEST_LSP_RECHECK";
        if std::env::var_os(CHILD).is_none() {
            let home = tempfile::tempdir().unwrap();
            let shell = home.path().join("shell");
            fs::write(
                &shell,
                r#"#!/bin/sh
if [ "$2" = "-i" ]; then
    printf x >> "$HOME/lookups"
    if [ -d "$HOME/new tools" ]; then PATH="$HOME/new tools:$PATH"; fi
fi
printf '__TERAX_ENV__PATH=%s\0__TERAX_ENV__' "$PATH"
"#,
            )
            .unwrap();
            fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .arg("recheck_picks_up_an_installed_directory_without_refreshing_every_row")
                .env_clear()
                .envs(std::env::vars_os().filter(|(k, _)| k == "LD_LIBRARY_PATH"))
                .env(CHILD, "1")
                .env("HOME", home.path())
                .env("SHELL", shell)
                .env("PATH", home.path())
                .current_dir(home.path())
                .status()
                .unwrap();
            assert!(status.success());
            assert_eq!(fs::read(home.path().join("lookups")).unwrap(), b"xx");
            return;
        }

        let state = LspState::default();
        let detect = |request| state.detect_command(serde_json::from_value(request).unwrap());
        let name = "fixture-language-server";
        let probe = |command: &str, refresh| {
            state.probe(command, refresh, || resolve_server_path(command, false))
        };
        assert!(probe(name, false).is_none());
        assert!(probe("launcher", false).is_none());
        let bin = PathBuf::from(std::env::var_os("HOME").unwrap()).join("new tools");
        fs::create_dir(&bin).unwrap();
        let server = bin.join(name);
        fs::write(&server, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&server, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(bin.join("fixture-note"), "plain text").unwrap();
        // The launcher is on the old PATH, but its interpreter was just installed.
        fs::write("launcher", "#!/usr/bin/env fixture-language-server\n").unwrap();
        fs::set_permissions("launcher", fs::Permissions::from_mode(0o700)).unwrap();
        assert!(probe("another-missing-server", true).is_none());
        assert!(probe("launcher", false).is_none());
        assert!(probe("launcher", true).is_some());
        assert!(probe(name, false).is_none());
        assert_eq!(fs::read("lookups").unwrap(), b"x");
        assert!(detect(json!({"recheck": "launcher"})).is_some());
        let (launcher, path) = resolve_server("launcher", false).unwrap();
        let mut extra = HashMap::new();
        apply_server_path(&mut extra, path);
        assert!(Command::new(launcher)
            .envs(server_env_overlay().iter())
            .envs(&extra)
            .status()
            .unwrap()
            .success());
        let found = detect(json!({"recheck": name}));
        assert!(found.is_some(), "recheck missed the new directory");
        assert_eq!(resolve_server(name, false).unwrap().0, server);
        assert_eq!(probe(name, false), found);
        assert!(resolve_binary(name).is_none());
        assert!(detect(json!(name)).is_none());
        assert!(detect(json!({"recheck": "fixture-note"})).is_none());
    }
}
