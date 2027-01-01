//! GUI-launched apps get a bare PATH on macOS, and servers like
//! typescript-language-server need the user's PATH themselves to find
//! `node`. Capture the login shell env once, reuse for detect and spawn.
//! What it does not know is looked up in the PATH of an interactive shell:
//! many installers write only to `.zshrc` or `.bashrc`. When Terax is
//! configured to use another shell, that shell is the one asked.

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
static TERMINAL: Mutex<Option<(Instant, Env)>> = Mutex::new(None);
static WIDER_PATH_AT: Mutex<Option<Instant>> = Mutex::new(None);
static CONFIGURED_SHELL: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Serializes actual shell changes with each other, without making unchanged
/// calls wait for an in-flight wider-PATH capture.
static CONFIGURED_SHELL_SETTER: Mutex<()> = Mutex::new(());

/// Remembers the shell Terax opens terminals with (Settings →
/// `terminalShell`), so environment probes ask the same shell instead of the
/// login shell. Blank, missing or non-interactive programs keep the login
/// shell. Returns whether the configured shell changed, so callers can drop
/// cached probe results.
pub fn set_configured_shell(shell: &str) -> bool {
    let path = configured_shell(shell);
    // Only a change takes the setter lock: an unchanged shell returns at once
    // instead of waiting for a capture holding WIDER_PATH_AT. A concurrent call
    // for the same new shell still waits here until the previous change has
    // invalidated the cached environment.
    let _setter = CONFIGURED_SHELL_SETTER
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    {
        let configured = CONFIGURED_SHELL
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *configured == path {
            return false;
        }
    }
    // Wait for any in-flight wider-PATH capture before storing the new shell
    // and clearing the caches, so an old capture cannot repopulate them after
    // invalidation.
    let mut last = WIDER_PATH_AT.lock().unwrap_or_else(PoisonError::into_inner);
    *CONFIGURED_SHELL
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = path;
    *ENV.lock().unwrap_or_else(PoisonError::into_inner) = None;
    *TERMINAL.lock().unwrap_or_else(PoisonError::into_inner) = None;
    *last = None;
    true
}

/// Only shells whose arguments match the capture below (`-l -i -c`) are used;
/// other configured programs keep the login shell rather than failing it.
/// The path must also pass the enumerated-shell allow-list used by terminal
/// spawning, so an environment probe cannot execute an arbitrary binary.
fn configured_shell(shell: &str) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let validated =
            crate::modules::pty::shell_init::sanitize_shell_override(Some(shell.to_string()))?;
        let path = PathBuf::from(validated);
        let name = path.file_name()?.to_str()?;
        matches!(
            name,
            "zsh" | "bash" | "fish" | "sh" | "dash" | "ksh" | "mksh"
        )
        .then_some(path)
    }
    #[cfg(not(unix))]
    {
        let _ = shell;
        None
    }
}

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
    capture_shell(&["-l", "-c"], |_| {}).unwrap_or_else(|| {
        log::warn!("lsp: login shell env capture failed, using process env");
        HashMap::new()
    })
}

/// Runs `capture` with `shell` first, falling back to `login` when the
/// configured shell is unavailable or does not answer.
#[cfg(unix)]
fn capture_with_fallback(
    shell: &Path,
    login: &Path,
    flags: &[&str],
    prepare: impl Fn(&mut std::process::Command) + Copy,
) -> Option<HashMap<String, String>> {
    capture(shell, flags, prepare).or_else(|| {
        (login != shell)
            .then(|| capture(login, flags, prepare))
            .flatten()
    })
}

/// Runs `capture` with the configured shell first, falling back to the login
/// shell when it is unavailable or does not answer.
#[cfg(unix)]
fn capture_shell(
    flags: &[&str],
    prepare: impl Fn(&mut std::process::Command) + Copy,
) -> Option<HashMap<String, String>> {
    capture_with_fallback(&shell(), &login_shell(), flags, prepare)
}

/// What a program gets when the person starts it by hand in a new terminal: also
/// what only an interactive shell sets. For sessions they open in a pane, never
/// for programs Terax runs by itself. Empty on Windows, where it is inherited.
pub fn terminal_env() -> Env {
    let mut last = TERMINAL.lock().unwrap_or_else(PoisonError::into_inner);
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
    let read = |shell: &Path, flags: &[&str]| {
        capture(shell, flags, |cmd| {
            for (key, value) in crate::modules::workspace::appimage_env_overrides() {
                match value {
                    Some(value) => cmd.env(key, value),
                    None => cmd.env_remove(key),
                };
            }
        })
    };
    let shell = shell();
    // Something in the interactive files can hang without a terminal.
    let mut env = read(&shell, &["-l", "-i", "-c"]).or_else(|| read(&shell, &["-l", "-c"]));
    if env.is_none() {
        let login = login_shell();
        if login != shell {
            env = read(&login, &["-l", "-i", "-c"]).or_else(|| read(&login, &["-l", "-c"]));
        }
    }
    let mut env = env.unwrap_or_default();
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
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let path = server_env_overlay()
        .get("PATH")
        .cloned()
        .or_else(|| std::env::var("PATH").ok());
    which::which_in(command, path, cwd).ok()
}

/// Adds the folders only an interactive shell knows, unless that was done less
/// than `fresh` ago. Only its PATH is taken: other variables of an interactive
/// shell, such as keys, are not for programs that Terax starts.
fn look_further(fresh: Duration) {
    let mut last = WIDER_PATH_AT.lock().unwrap_or_else(PoisonError::into_inner);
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
    CONFIGURED_SHELL
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(login_shell)
}

#[cfg(unix)]
fn login_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|shell| !shell.is_empty())
        .map_or_else(|| "/bin/sh".into(), PathBuf::from)
}

#[cfg(unix)]
fn wider_path() -> Option<String> {
    let path = capture_shell(&["-l", "-i", "-c"], |_| {})?.remove("PATH");
    if path.is_none() {
        log::warn!("lsp: the interactive shell has no PATH");
    }
    path
}

/// An installer changes the PATH of the user in the registry, not here.
#[cfg(windows)]
fn wider_path() -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ,
        RRF_RT_REG_SZ,
    };
    fn read(root: HKEY, key: &str) -> Option<String> {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (key, name) = (wide(key), wide("Path"));
        let mut buffer = vec![0u16; 32 * 1024];
        let mut bytes = (buffer.len() * 2) as u32;
        // Expands variables such as %USERPROFILE%.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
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

    /// Tests that swap the process-wide configured shell take turns.
    #[cfg(unix)]
    static CONFIGURED_SHELL_TEST_LOCK: Mutex<()> = Mutex::new(());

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

    #[cfg(unix)]
    #[test]
    fn resolve_binary_finds_sh() {
        let p = resolve_binary("sh").expect("sh must resolve");
        assert!(p.is_absolute());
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
    fn executable(dir: &Path, name: &str, content: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn configured_shell_accepts_enumerated_shells_and_ignores_other_programs() {
        let dir = tempfile::tempdir().unwrap();
        let fish = executable(dir.path(), "fish", "#!/bin/sh\n");
        assert_eq!(configured_shell(fish.to_str().unwrap()), None);
        let nu = executable(dir.path(), "nu", "#!/bin/sh\n");
        assert_eq!(configured_shell(nu.to_str().unwrap()), None);
        assert_eq!(configured_shell(""), None);
        assert_eq!(configured_shell("   "), None);
        assert_eq!(configured_shell("/nowhere/terax-no-such-shell"), None);
        if let Some(shell) = crate::modules::pty::shell_init::list_shells()
            .into_iter()
            .find(|s| {
                matches!(
                    s.name.as_str(),
                    "zsh" | "bash" | "fish" | "sh" | "dash" | "ksh" | "mksh"
                )
            })
        {
            assert_eq!(
                configured_shell(&shell.path),
                Some(PathBuf::from(&shell.path))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_configured_shell_falls_back_to_the_login_shell() {
        let dir = tempfile::tempdir().unwrap();
        let broken = executable(dir.path(), "fish", "#!/bin/sh\nexit 1\n");
        let env = capture_with_fallback(&broken, Path::new("/bin/sh"), &["-l", "-c"], |_| {})
            .expect("the login shell answers when the configured shell fails");
        assert!(env.contains_key("PATH"));

        let working = executable(
            dir.path(),
            "bash",
            "#!/bin/sh\nexport TERAX_TEST_SHELL=configured\nprintf %s __TERAX_ENV__\n/usr/bin/env -0\nprintf %s __TERAX_ENV__\n",
        );
        let env = capture_with_fallback(&working, Path::new("/bin/sh"), &["-l", "-c"], |_| {})
            .expect("the configured shell answers");
        assert_eq!(
            env.get("TERAX_TEST_SHELL").map(String::as_str),
            Some("configured")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_configured_shell_provides_the_probed_environment() {
        let _guard = CONFIGURED_SHELL_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let fish = executable(
            dir.path(),
            "fish",
            "#!/bin/sh\nexport TERAX_TEST_SHELL=configured\nprintf %s __TERAX_ENV__\n/usr/bin/env -0\nprintf %s __TERAX_ENV__\n",
        );
        crate::modules::pty::shell_init::allow_test_shell(&fish);

        assert!(set_configured_shell(fish.to_str().unwrap()));
        assert_eq!(shell(), fish);
        let env = capture(&shell(), &["-l", "-c"], |_| {}).unwrap();
        assert_eq!(
            env.get("TERAX_TEST_SHELL").map(String::as_str),
            Some("configured")
        );

        assert!(set_configured_shell(""));
        assert_ne!(shell(), fish);
    }

    #[cfg(unix)]
    #[test]
    fn changing_the_configured_shell_drops_the_cached_environment() {
        let _guard = CONFIGURED_SHELL_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let first_dir = dir.path().join("first");
        std::fs::create_dir_all(&first_dir).unwrap();
        let first = executable(
            &first_dir,
            "fish",
            "#!/bin/sh\nexport TERAX_TEST_SHELL=first\nprintf %s __TERAX_ENV__\n/usr/bin/env -0\nprintf %s __TERAX_ENV__\n",
        );
        let second_dir = dir.path().join("second");
        std::fs::create_dir_all(&second_dir).unwrap();
        let second = executable(
            &second_dir,
            "fish",
            "#!/bin/sh\nexport TERAX_TEST_SHELL=second\nprintf %s __TERAX_ENV__\n/usr/bin/env -0\nprintf %s __TERAX_ENV__\n",
        );
        crate::modules::pty::shell_init::allow_test_shell(&first);
        crate::modules::pty::shell_init::allow_test_shell(&second);

        assert!(set_configured_shell(first.to_str().unwrap()));
        assert_eq!(
            server_env_overlay()
                .get("TERAX_TEST_SHELL")
                .map(String::as_str),
            Some("first")
        );
        assert!(!set_configured_shell(first.to_str().unwrap()));
        assert_eq!(
            server_env_overlay()
                .get("TERAX_TEST_SHELL")
                .map(String::as_str),
            Some("first")
        );
        assert!(set_configured_shell(second.to_str().unwrap()));
        assert_eq!(
            server_env_overlay()
                .get("TERAX_TEST_SHELL")
                .map(String::as_str),
            Some("second")
        );

        assert!(set_configured_shell(""));
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_change_waits_for_invalidation_before_taking_effect() {
        let _guard = CONFIGURED_SHELL_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let first = executable(dir.path(), "bash", "#!/bin/sh\n");
        let second_dir = dir.path().join("second");
        std::fs::create_dir_all(&second_dir).unwrap();
        let second = executable(&second_dir, "bash", "#!/bin/sh\n");
        crate::modules::pty::shell_init::allow_test_shell(&first);
        crate::modules::pty::shell_init::allow_test_shell(&second);

        assert!(set_configured_shell(first.to_str().unwrap()));
        let held = WIDER_PATH_AT.lock().unwrap_or_else(PoisonError::into_inner);
        let (tx, rx) = std::sync::mpsc::channel();
        let target = second.clone();
        let handle = std::thread::spawn(move || {
            let _ = tx.send(set_configured_shell(target.to_str().unwrap()));
        });
        // While a wider-PATH capture holds the lock, the change waits and the
        // old shell stays visible instead of being accepted as already set.
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(shell(), first);
        drop(held);
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        handle.join().unwrap();
        assert_eq!(shell(), second);

        assert!(set_configured_shell(""));
    }

    #[cfg(unix)]
    #[test]
    fn an_unchanged_shell_does_not_wait_for_an_in_flight_capture() {
        let _guard = CONFIGURED_SHELL_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let first = executable(dir.path(), "bash", "#!/bin/sh\n");
        crate::modules::pty::shell_init::allow_test_shell(&first);

        assert!(set_configured_shell(first.to_str().unwrap()));
        let held = WIDER_PATH_AT.lock().unwrap_or_else(PoisonError::into_inner);
        let (tx, rx) = std::sync::mpsc::channel();
        let target = first.clone();
        let handle = std::thread::spawn(move || {
            let _ = tx.send(set_configured_shell(target.to_str().unwrap()));
        });
        // The unchanged setting is answered without waiting for the capture.
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)).ok(),
            Some(false)
        );
        drop(held);
        handle.join().unwrap();
        assert_eq!(shell(), first);

        assert!(set_configured_shell(""));
    }
}
