use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use portable_pty::CommandBuilder;

use crate::modules::control::ShellControlEnv;
use crate::modules::workspace::{self, WorkspaceEnv};

#[cfg(windows)]
const BASHRC_SCRIPT: &str = include_str!("scripts/bashrc.bash");
#[cfg(windows)]
const ZSHENV_SCRIPT: &str = include_str!("scripts/zshenv.zsh");
#[cfg(windows)]
const ZPROFILE_SCRIPT: &str = include_str!("scripts/zprofile.zsh");
#[cfg(windows)]
const ZLOGIN_SCRIPT: &str = include_str!("scripts/zlogin.zsh");
#[cfg(windows)]
const ZSHRC_SCRIPT: &str = include_str!("scripts/zshrc.zsh");
#[cfg(windows)]
const FISH_INIT_SCRIPT: &str = include_str!("scripts/init.fish");
const FISH_REINSTALL_PROMPT: &str =
    "functions -q __terax_install_prompt; and __terax_install_prompt";

#[cfg(windows)]
fn bashrc_script() -> &'static str {
    BASHRC_SCRIPT
}

#[cfg(windows)]
fn zshenv_script() -> &'static str {
    ZSHENV_SCRIPT
}

#[cfg(windows)]
fn zprofile_script() -> &'static str {
    ZPROFILE_SCRIPT
}

#[cfg(windows)]
fn zlogin_script() -> &'static str {
    ZLOGIN_SCRIPT
}

#[cfg(windows)]
fn zshrc_script() -> &'static str {
    ZSHRC_SCRIPT
}

#[cfg(windows)]
fn fish_init_script() -> &'static str {
    FISH_INIT_SCRIPT
}

pub fn build_command(
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
    control: Option<ShellControlEnv>,
) -> Result<CommandBuilder, String> {
    let shell = sanitize_shell_override(shell);
    #[cfg(unix)]
    {
        let _ = workspace;
        unix::build(cwd, blocks, shell, control)
    }
    #[cfg(windows)]
    {
        windows::build(cwd, workspace, blocks, shell, control)
    }
}

/// Temporary until Claude accepts our direct Kitty probe. Remove this
/// opt-in to retire the shim. Never set Claude variables on the PTY itself.
pub(super) fn direct_images(cmd: &mut CommandBuilder, native: bool) {
    cmd.env_remove("TERAX_DIRECT_IMAGES");
    if !native {
        return;
    }
    let Some(program) = cmd.get_argv().first() else {
        return;
    };
    match std::path::Path::new(program)
        .file_name()
        .and_then(|s| s.to_str())
    {
        Some("zsh" | "bash" | "bash.exe") => cmd.env("TERAX_DIRECT_IMAGES", "1"),
        #[cfg(unix)]
        Some("fish") => {
            cmd.arg("-C");
            cmd.arg(include_str!("scripts/claude-images.fish"));
        }
        _ => {}
    }
}

#[cfg(test)]
#[test]
fn only_native_integrated_shells_opt_in() {
    for (shell, native, enabled) in [
        ("zsh", true, true),
        ("bash", true, true),
        ("bash", false, false),
        ("wsl.exe", true, false),
        ("ssh", true, false),
        ("tmux", true, false),
    ] {
        let mut cmd = CommandBuilder::new(shell);
        cmd.env("TERAX_DIRECT_IMAGES", "1");
        cmd.env("CLAUDE_CODE_FORCE_TERMINAL_IMAGES", "0");
        direct_images(&mut cmd, native);
        assert_eq!(cmd.get_env("TERAX_DIRECT_IMAGES").is_some(), enabled);
        assert_eq!(
            cmd.get_env("CLAUDE_CODE_FORCE_TERMINAL_IMAGES"),
            Some(std::ffi::OsStr::new("0"))
        );
    }
}

/// Preserve the shell behind the WSL launcher for shell-specific input quoting.
pub fn launched_shell(cmd: &mut CommandBuilder) -> String {
    let program = cmd
        .get_argv()
        .first()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if program.eq_ignore_ascii_case("wsl.exe") {
        let shell = cmd
            .get_env("TERAX_WSL_LOGIN_SHELL")
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        cmd.env_remove("TERAX_WSL_LOGIN_SHELL");
        shell
    } else {
        program
    }
}

#[cfg(test)]
mod launched_shell_tests {
    use super::*;

    #[test]
    fn wsl_preserves_the_resolved_shell_instead_of_the_launcher() {
        for shell in [
            "/usr/bin/pwsh",
            "/bin/bash",
            "/usr/bin/fish",
            "/usr/bin/unknown",
        ] {
            let mut cmd = CommandBuilder::new("wsl.exe");
            cmd.env("TERAX_WSL_LOGIN_SHELL", shell);
            assert_eq!(launched_shell(&mut cmd), shell);
            assert!(cmd.get_env("TERAX_WSL_LOGIN_SHELL").is_none());
        }
        let mut direct = CommandBuilder::new("powershell.exe");
        assert_eq!(launched_shell(&mut direct), "powershell.exe");
    }
}

#[cfg(test)]
static TEST_EXTRA_SHELLS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) fn allow_test_shell(path: &Path) {
    TEST_EXTRA_SHELLS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(path.to_path_buf());
}

// Honor the override only if it matches an enumerated shell, so a tampered
// setting can't spawn an arbitrary binary across the IPC boundary.
pub(crate) fn sanitize_shell_override(shell: Option<String>) -> Option<String> {
    let candidate = shell
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let target = std::fs::canonicalize(&candidate).ok();
    let mut allowed = list_shells().into_iter().any(|s| {
        s.path == candidate || (target.is_some() && std::fs::canonicalize(&s.path).ok() == target)
    });
    #[cfg(test)]
    {
        allowed = allowed
            || TEST_EXTRA_SHELLS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|path| {
                    path.to_string_lossy() == candidate
                        || (target.is_some() && std::fs::canonicalize(path).ok() == target)
                });
    }
    if allowed {
        Some(candidate)
    } else {
        log::warn!("ignoring non-enumerated shell override '{candidate}'");
        None
    }
}

pub fn detect_shell_name() -> String {
    #[cfg(unix)]
    {
        let (_, path) = unix::Shell::detect();
        path.rsplit('/').next().unwrap_or("").to_string()
    }
    #[cfg(windows)]
    {
        windows_shell_path()
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    }
}

#[derive(serde::Serialize, specta::Type)]
pub struct ShellInfo {
    pub name: String,
    pub path: String,
    /// True when Terax injects OSC 7/133 integration for this shell (cwd
    /// tracking, command blocks, agent detection). Others spawn bare.
    pub integrated: bool,
}

pub fn list_shells() -> Vec<ShellInfo> {
    #[cfg(unix)]
    {
        unix::list_shells()
    }
    #[cfg(windows)]
    {
        windows::list_shells()
    }
}

fn ensure_utf8_locale(cmd: &mut CommandBuilder) {
    let is_utf8 = |v: &str| {
        let up = v.to_ascii_uppercase();
        up.contains("UTF-8") || up.contains("UTF8")
    };
    let already_utf8 = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|k| std::env::var(k).ok().as_deref().is_some_and(is_utf8));
    if already_utf8 {
        return;
    }
    #[cfg(target_os = "macos")]
    let fallback = "en_US.UTF-8";
    #[cfg(all(unix, not(target_os = "macos")))]
    let fallback = "C.UTF-8";
    #[cfg(windows)]
    let fallback = "en_US.UTF-8";
    cmd.env("LANG", fallback);
}

pub(super) fn agent_command(
    argv: Vec<String>,
    cwd: String,
    control: Option<ShellControlEnv>,
    native: bool,
) -> Result<CommandBuilder, String> {
    let binary = match argv.as_slice() {
        [binary, action, id]
            if ((binary == "claude" && action == "--resume")
                || (binary == "codex" && action == "resume"))
                && terax_orchestrator::valid_thread_id(id) =>
        {
            binary
        }
        [binary, remote, url, action, id]
            if binary == "codex"
                && remote == "--remote"
                && url == "unix://"
                && action == "resume"
                && terax_orchestrator::valid_thread_id(id) =>
        {
            binary
        }
        [binary, action, id]
            if binary == "claude"
                && action == "attach"
                && id.len() == 8
                && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            binary
        }
        _ => return Err("Invalid agent command".into()),
    };
    let program = crate::modules::lsp::env::resolve_binary(binary).ok_or("Agent CLI not found")?;
    let mut command = CommandBuilder::new(program);
    command.args(&argv[1..]);
    apply_terminal_env(
        &mut command,
        &crate::modules::lsp::env::terminal_env(),
        control.as_ref(),
    );
    command.cwd(cwd);
    resume_images(&mut command, binary, native);
    Ok(command)
}

/// No shell runs before the program, so it gets what the shell would have set.
fn apply_terminal_env(
    cmd: &mut CommandBuilder,
    env: &std::collections::HashMap<String, String>,
    control: Option<&ShellControlEnv>,
) {
    for (key, value) in env {
        cmd.env(key, value);
    }
    apply_common(cmd, None, false, control);
    if let Some(path) = env.get("PATH") {
        let ours = control.and_then(|control| control.cli_bin_dir.clone());
        let folders = ours.into_iter().chain(std::env::split_paths(path));
        if let Ok(path) = std::env::join_paths(folders) {
            cmd.env("PATH", path);
        }
    }
}

// List resumes and foreground attaches bypass shell integration. Only a
// validated, interactive Claude argv reaches this point, never a worker.
fn resume_images(cmd: &mut CommandBuilder, binary: &str, native: bool) {
    const SWITCH: &str = "CLAUDE_CODE_FORCE_TERMINAL_IMAGES";
    if native
        && binary == "claude"
        && cmd.get_env(SWITCH).is_none()
        && [
            "TMUX",
            "STY",
            "ZELLIJ",
            "ZELLIJ_SESSION_NAME",
            "SSH_CONNECTION",
            "SSH_TTY",
            "SSH_CLIENT",
            "TERAX_MANAGED_WORKER",
        ]
        .iter()
        .all(|key| cmd.get_env(*key).is_none_or(|value| value.is_empty()))
    {
        cmd.env(SWITCH, "1");
    }
}

fn apply_common(
    cmd: &mut CommandBuilder,
    cwd: Option<String>,
    blocks: bool,
    control: Option<&ShellControlEnv>,
) {
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERAX_TERMINAL", "1");
    if blocks {
        cmd.env("TERAX_BLOCKS", "1");
    } else {
        // A nested terminal can inherit its parent's block-mode setting.
        cmd.env_remove("TERAX_BLOCKS");
    }
    let appimage_overrides = workspace::appimage_env_overrides();
    let clean_path = match appimage_overrides.iter().find(|(key, _)| *key == "PATH") {
        Some((_, value)) => value.clone(),
        None => std::env::var_os("PATH"),
    };
    for (key, value) in appimage_overrides {
        match value {
            Some(v) => {
                cmd.env(key, v);
            }
            None => {
                cmd.env_remove(key);
            }
        }
    }
    if let Some(control) = control {
        cmd.env("TERAX_CONTROL_ADDR", &control.address);
        cmd.env("TERAX_CONTROL_TOKEN", &control.token);
        cmd.env("TERAX_PANE_ID", control.pane_id.to_string());
        if let Some(path) = &control.cli_path {
            cmd.env("TERAX_CLI", path);
        }
        if let Some(bin_dir) = &control.cli_bin_dir {
            let paths = std::iter::once(bin_dir.clone()).chain(
                clean_path
                    .as_deref()
                    .into_iter()
                    .flat_map(std::env::split_paths),
            );
            if let Ok(path) = std::env::join_paths(paths) {
                cmd.env("PATH", path);
            }
        }
    }
    ensure_utf8_locale(cmd);

    let resolved_cwd = cwd
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| workspace::launch_cwd_snapshot().filter(|p| p.is_dir()))
        .or_else(|| dirs::home_dir().filter(|p| p.is_dir()));
    if let Some(cwd) = resolved_cwd {
        #[cfg(windows)]
        let cwd = PathBuf::from(cwd.to_string_lossy().replace('/', "\\"));
        log::info!("pty cwd: {}", cwd.display());
        cmd.cwd(cwd);
    } else {
        log::warn!("pty cwd: no usable directory, inheriting from process");
    }
}

/// Replaces the file in one step, because a shell may be starting from it. The
/// terminals of the last run all open at once and find the same old file after
/// an update, so they take turns. Another Terax has its own temporary name.
fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    if fs::read_to_string(path).is_ok_and(|existing| existing == content) {
        return Ok(());
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".__terax_tmp__{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, content)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("write {}: {e}", path.display())
        })
}

#[cfg(test)]
#[test]
fn terminals_that_open_together_all_get_the_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".zshrc");
    for round in 0..50 {
        let content = format!("# {round}\n").repeat(400);
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    write_if_changed(&path, &content).unwrap();
                    assert_eq!(fs::read_to_string(&path).unwrap(), content);
                });
            }
        });
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::path::{Path, PathBuf};

    use portable_pty::CommandBuilder;

    use super::write_if_changed;

    const ZSHENV: &str = include_str!("scripts/zshenv.zsh");
    const ZPROFILE: &str = include_str!("scripts/zprofile.zsh");
    const ZLOGIN: &str = include_str!("scripts/zlogin.zsh");
    const ZSHRC: &str = concat!(
        include_str!("scripts/zshrc.zsh"),
        "\n",
        include_str!("scripts/claude-images.sh")
    );
    const BASHRC: &str = concat!(
        include_str!("scripts/bashrc.bash"),
        "\n",
        include_str!("scripts/claude-images.sh")
    );
    const FISH_INIT: &str = include_str!("scripts/init.fish");

    pub enum Shell {
        Zsh,
        Bash,
        Fish,
        Other,
    }

    impl Shell {
        pub fn classify(path: &str) -> Shell {
            match path.rsplit('/').next().unwrap_or("") {
                "zsh" => Shell::Zsh,
                "bash" => Shell::Bash,
                "fish" => Shell::Fish,
                _ => Shell::Other,
            }
        }

        pub fn detect() -> (Shell, String) {
            let path = login_shell()
                .or_else(|| std::env::var("SHELL").ok())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/zsh".into());
            (Self::classify(&path), path)
        }

        // A configured override wins only when it points at a real file;
        // otherwise fall back to the user's login shell.
        pub fn resolve(shell_override: Option<String>) -> (Shell, String) {
            if let Some(path) = shell_override
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                if Path::new(&path).is_file() {
                    return (Self::classify(&path), path);
                }
                log::warn!("configured shell '{path}' not found, using auto-detect");
            }
            Self::detect()
        }
    }

    fn login_shell() -> Option<String> {
        use std::ffi::CStr;
        unsafe {
            let uid = libc::getuid();
            let pw = libc::getpwuid(uid);
            if pw.is_null() {
                return None;
            }
            let shell_ptr = (*pw).pw_shell;
            if shell_ptr.is_null() {
                return None;
            }
            CStr::from_ptr(shell_ptr).to_str().ok().map(String::from)
        }
    }

    pub fn list_shells() -> Vec<super::ShellInfo> {
        use std::collections::HashSet;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let (_, login) = Shell::detect();
        let mut candidates = vec![login];
        if let Ok(content) = fs::read_to_string("/etc/shells") {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                candidates.push(line.to_string());
            }
        }
        for path in candidates {
            if !seen.insert(path.clone()) || !Path::new(&path).is_file() {
                continue;
            }
            let integrated = !matches!(Shell::classify(&path), Shell::Other);
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            out.push(super::ShellInfo {
                name,
                path,
                integrated,
            });
        }
        out
    }

    pub fn build(
        cwd: Option<String>,
        blocks: bool,
        shell_override: Option<String>,
        control: Option<super::ShellControlEnv>,
    ) -> Result<CommandBuilder, String> {
        let (shell, shell_path) = Shell::resolve(shell_override);
        let mut cmd = CommandBuilder::new(&shell_path);
        super::apply_common(&mut cmd, cwd, blocks, control.as_ref());
        apply_shell_init(&mut cmd, &shell, &shell_path);
        Ok(cmd)
    }

    /// What the child zsh gets as `TERAX_USER_ZDOTDIR`.
    #[derive(Debug, PartialEq, Eq)]
    enum UserZdotdir {
        /// The inherited `ZDOTDIR` is the user's own.
        Set(String),
        /// This app was started from a zsh that Terax integrated: `ZDOTDIR` is
        /// the integration directory and the inherited variable still names
        /// the user's.
        Keep,
        /// No `ZDOTDIR`: a left-over value must not outlive what it described.
        Clear,
    }

    fn user_zdotdir_for(inherited_zdotdir: Option<&str>, integration: &Path) -> UserZdotdir {
        match inherited_zdotdir.filter(|value| !value.is_empty()) {
            Some(user) if Path::new(user) != integration => UserZdotdir::Set(user.to_string()),
            Some(_) => UserZdotdir::Keep,
            None => UserZdotdir::Clear,
        }
    }

    fn apply_shell_init(cmd: &mut CommandBuilder, shell: &Shell, shell_path: &str) {
        match shell {
            Shell::Zsh => {
                match prepare_zdotdir() {
                    Ok(zdotdir) => {
                        // Guard against Terax-in-Terax :)
                        match user_zdotdir_for(std::env::var("ZDOTDIR").ok().as_deref(), &zdotdir) {
                            UserZdotdir::Set(user) => {
                                cmd.env("TERAX_USER_ZDOTDIR", user);
                            }
                            UserZdotdir::Keep => {}
                            UserZdotdir::Clear => {
                                cmd.env_remove("TERAX_USER_ZDOTDIR");
                            }
                        }
                        cmd.env("ZDOTDIR", &zdotdir);
                    }
                    Err(e) => {
                        log::warn!("zsh shell integration disabled: {e}");
                    }
                }
                // Login shell so /etc/zprofile runs path_helper on macOS — without
                // this, GUI-launched apps get a minimal PATH missing Homebrew.
                cmd.arg("-l");
            }
            Shell::Bash => {
                match prepare_bash_rcfile() {
                    Ok(rc) => {
                        cmd.arg("--rcfile");
                        cmd.arg(rc);
                    }
                    Err(e) => {
                        log::warn!("bash shell integration disabled: {e}");
                    }
                }
                // bash ignores --rcfile under -l, so we use -i and source
                // /etc/profile from inside our rcfile to emulate login init.
                cmd.arg("-i");
            }
            Shell::Fish => {
                if let Err(e) = prepare_fish_conf_d() {
                    log::warn!("fish shell integration disabled: {e}");
                }
                // fish 4.0+ writes its own OSC 133 A/B; ours would double it.
                cmd.env("fish_features", "no-mark-prompt");
                cmd.arg("-i");
                // Re-assert our prompt after config.fish (-C runs last), so a
                // framework prompt (starship etc.) loaded there can't override
                // the markers and break cwd tracking.
                cmd.arg("-C");
                cmd.arg(super::FISH_REINSTALL_PROMPT);
            }
            Shell::Other => {
                log::info!(
                    "unsupported shell '{}', spawning without integration",
                    shell_path
                );
            }
        }
    }

    fn integration_root() -> Result<PathBuf, String> {
        let home = dirs::home_dir().ok_or_else(|| "could not resolve home dir".to_string())?;
        let root = home.join(".cache").join("terax").join("shell-integration");
        fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        Ok(root)
    }

    fn prepare_zdotdir() -> Result<PathBuf, String> {
        let dir = integration_root()?.join("zsh");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        write_if_changed(&dir.join(".zshenv"), ZSHENV)?;
        write_if_changed(&dir.join(".zprofile"), ZPROFILE)?;
        write_if_changed(&dir.join(".zshrc"), ZSHRC)?;
        write_if_changed(&dir.join(".zlogin"), ZLOGIN)?;
        Ok(dir)
    }

    fn prepare_bash_rcfile() -> Result<PathBuf, String> {
        let dir = integration_root()?.join("bash");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let rc = dir.join("bashrc");
        write_if_changed(&rc, BASHRC)?;
        Ok(rc)
    }

    fn fish_config_base(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
        xdg.filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".config")))
    }

    fn prepare_fish_conf_d() -> Result<(), String> {
        let base = fish_config_base(
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            dirs::home_dir(),
        )
        .ok_or_else(|| "could not resolve fish config dir".to_string())?;
        let dir = base.join("fish").join("conf.d");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        write_if_changed(&dir.join("terax.fish"), FISH_INIT)?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn classify_maps_known_shells() {
            assert!(matches!(Shell::classify("/bin/zsh"), Shell::Zsh));
            assert!(matches!(Shell::classify("/usr/bin/bash"), Shell::Bash));
            assert!(matches!(
                Shell::classify("/opt/homebrew/bin/fish"),
                Shell::Fish
            ));
            assert!(matches!(Shell::classify("/bin/sh"), Shell::Other));
            assert!(matches!(Shell::classify("/usr/bin/nu"), Shell::Other));
        }

        #[test]
        fn resolve_uses_an_existing_override() {
            let exe = std::env::current_exe().unwrap();
            let path = exe.to_string_lossy().into_owned();
            let (_, resolved) = Shell::resolve(Some(path.clone()));
            assert_eq!(resolved, path);
        }

        #[test]
        fn resolve_falls_back_when_override_missing() {
            let (_, path) = Shell::resolve(Some("/no/such/shell/xyz".into()));
            assert!(!path.is_empty());
            assert_ne!(path, "/no/such/shell/xyz");
        }

        #[test]
        fn resolve_falls_back_on_empty_override() {
            let (_, fallback) = Shell::resolve(Some("   ".into()));
            let (_, detected) = Shell::detect();
            assert_eq!(fallback, detected);
        }

        #[test]
        fn the_users_zdotdir_survives_a_terax_started_from_an_integrated_zsh() {
            let integration = Path::new("/cache/terax/shell-integration/zsh");
            assert_eq!(
                user_zdotdir_for(Some("/home/me/.config/zsh"), integration),
                UserZdotdir::Set("/home/me/.config/zsh".into())
            );
            // Launched by a command in another Terax terminal: keep the
            // TERAX_USER_ZDOTDIR it inherited.
            assert_eq!(
                user_zdotdir_for(Some("/cache/terax/shell-integration/zsh"), integration),
                UserZdotdir::Keep
            );
            assert_eq!(user_zdotdir_for(None, integration), UserZdotdir::Clear);
            assert_eq!(user_zdotdir_for(Some(""), integration), UserZdotdir::Clear);
        }

        #[test]
        fn zsh_starts_from_the_integration_dir_and_forgets_a_stale_user_zdotdir() {
            let mut cmd = CommandBuilder::new("/bin/zsh");
            cmd.env("TERAX_USER_ZDOTDIR", "/left/over/from/a/parent/terminal");
            apply_shell_init(&mut cmd, &Shell::Zsh, "/bin/zsh");
            let zdotdir = cmd.get_env("ZDOTDIR").expect("ZDOTDIR is set");
            assert!(Path::new(zdotdir).ends_with("shell-integration/zsh"));
            assert!(cmd.get_argv().iter().any(|arg| arg == "-l"));
            match std::env::var("ZDOTDIR") {
                Ok(user) if !user.is_empty() && Path::new(&user) != Path::new(zdotdir) => {
                    assert_eq!(
                        cmd.get_env("TERAX_USER_ZDOTDIR"),
                        Some(std::ffi::OsStr::new(&user))
                    );
                }
                _ => assert_eq!(cmd.get_env("TERAX_USER_ZDOTDIR"), None),
            }
            for file in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
                assert!(Path::new(zdotdir).join(file).is_file(), "{file}");
            }
        }

        #[test]
        fn fish_config_home_follows_xdg_config_home() {
            let root = std::env::current_dir().expect("cwd");
            let xdg = root.join("xdg");
            let home = root.join("home");
            assert_eq!(
                fish_config_base(Some(xdg.clone()), Some(home.clone())),
                Some(xdg)
            );
            assert_eq!(
                fish_config_base(Some(PathBuf::from("relative")), Some(home.clone())),
                Some(home.join(".config"))
            );
            assert_eq!(
                fish_config_base(None, Some(home.clone())),
                Some(home.join(".config"))
            );
            assert_eq!(fish_config_base(None, None), None);
        }

        #[test]
        fn builds_unix_fish_launch_with_post_config_rewrap() {
            let mut cmd = CommandBuilder::new("/usr/bin/fish");
            apply_shell_init(&mut cmd, &Shell::Fish, "/usr/bin/fish");
            let argv: Vec<_> = cmd
                .get_argv()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                argv,
                vec![
                    "/usr/bin/fish".to_string(),
                    "-i".to_string(),
                    "-C".to_string(),
                    super::super::FISH_REINSTALL_PROMPT.to_string(),
                ]
            );
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::fs;
    use std::path::PathBuf;

    use crate::modules::workspace::WorkspaceEnv;
    use portable_pty::CommandBuilder;

    use super::write_if_changed;

    const PROFILE_PS1: &str = include_str!("scripts/profile.ps1");

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum ShellKind {
        Zsh,
        Bash,
        Fish,
        Other,
    }

    impl ShellKind {
        fn from_path(path: &str) -> Self {
            match path.rsplit('/').next().unwrap_or("") {
                "zsh" => Self::Zsh,
                "bash" => Self::Bash,
                "fish" => Self::Fish,
                _ => Self::Other,
            }
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum WslShellIntegration {
        Zsh {
            zdotdir: String,
            user_zdotdir: Option<String>,
        },
        Bash {
            rcfile: String,
        },
        Fish,
        None,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct WslLaunchSpec {
        args: Vec<String>,
    }

    pub fn build(
        cwd: Option<String>,
        workspace: WorkspaceEnv,
        blocks: bool,
        shell: Option<String>,
        control: Option<super::ShellControlEnv>,
    ) -> Result<CommandBuilder, String> {
        if let WorkspaceEnv::Wsl { distro } = workspace {
            let _ = (blocks, shell, control);
            return build_wsl(cwd, distro);
        }
        let shell_path = shell
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .unwrap_or_else(super::windows_shell_path);
        let shell_name = shell_path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let is_powershell = shell_name == "pwsh.exe" || shell_name == "powershell.exe";
        let is_bash = shell_name == "bash.exe";
        let is_cmd = shell_name == "cmd.exe";

        let mut cmd = CommandBuilder::new(&shell_path);
        super::apply_common(&mut cmd, cwd, blocks, control.as_ref());

        if is_cmd {
            let host = std::env::var("COMPUTERNAME").unwrap_or_default();
            let existing = std::env::var("PROMPT").ok();
            cmd.env("PROMPT", super::cmd_prompt(&host, existing.as_deref()));
        }

        if is_powershell {
            match prepare_ps_profile() {
                Ok(profile) => {
                    cmd.arg("-NoLogo");
                    cmd.arg("-NoExit");
                    cmd.arg("-ExecutionPolicy");
                    cmd.arg("Bypass");
                    cmd.arg("-File");
                    cmd.arg(profile);
                }
                Err(e) => {
                    log::warn!("powershell shell integration disabled: {e}");
                }
            }
        } else if is_bash {
            // git-bash's /etc/profile cd's to $HOME unless CHERE_INVOKING is
            // set; keep the cwd we configured in apply_common.
            cmd.env("CHERE_INVOKING", "1");
            // Native git-bash: same OSC 7/133 rcfile as Unix bash, in the
            // forward-slash form MSYS bash accepts.
            match prepare_bash_rcfile() {
                Ok(rc) => {
                    cmd.arg("--rcfile");
                    cmd.arg(rc.to_string_lossy().replace('\\', "/"));
                    cmd.arg("-i");
                }
                Err(e) => {
                    log::warn!("bash shell integration disabled: {e}");
                }
            }
        } else {
            log::info!("spawning {} without shell integration", shell_name);
        }

        log::info!("spawning Windows shell: {}", shell_path.display());
        Ok(cmd)
    }

    fn build_wsl(cwd: Option<String>, distro: String) -> Result<CommandBuilder, String> {
        crate::modules::workspace::validate_wsl_distro_name(&distro)?;
        let shell_path = crate::modules::workspace::wsl_login_shell(distro.clone())?;
        let shell_kind = ShellKind::from_path(&shell_path);
        let integration = match shell_kind {
            ShellKind::Zsh => match prepare_wsl_zdotdir(&distro) {
                Ok(zdotdir) => {
                    let user_zdotdir = match probe_wsl_zdotdir(&distro, &shell_path) {
                        Ok(path) if !path.is_empty() && path != zdotdir => Some(path),
                        Ok(_) => None,
                        Err(e) => {
                            log::warn!("WSL zsh ZDOTDIR probe failed for {distro}: {e}");
                            None
                        }
                    };
                    WslShellIntegration::Zsh {
                        zdotdir,
                        user_zdotdir,
                    }
                }
                Err(e) => {
                    log::warn!("WSL zsh shell integration disabled for {distro}: {e}");
                    WslShellIntegration::None
                }
            },
            ShellKind::Bash => match prepare_wsl_bash_rcfile(&distro) {
                Ok(rcfile) => WslShellIntegration::Bash { rcfile },
                Err(e) => {
                    log::warn!("WSL bash shell integration disabled for {distro}: {e}");
                    WslShellIntegration::None
                }
            },
            ShellKind::Fish => match prepare_wsl_fish_conf_d(&distro) {
                Ok(()) => WslShellIntegration::Fish,
                Err(e) => {
                    log::warn!("WSL fish shell integration disabled for {distro}: {e}");
                    WslShellIntegration::None
                }
            },
            ShellKind::Other => {
                log::info!(
                    "unsupported WSL shell '{}', spawning without integration",
                    shell_path
                );
                WslShellIntegration::None
            }
        };
        let spec = build_wsl_launch_spec(
            cwd.as_deref(),
            &distro,
            &shell_path,
            shell_kind,
            integration,
        );
        let mut cmd = CommandBuilder::new("wsl.exe");
        cmd.env("TERAX_WSL_LOGIN_SHELL", &shell_path);
        for arg in &spec.args {
            cmd.arg(arg);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERAX_TERMINAL", "1");
        super::ensure_utf8_locale(&mut cmd);
        log::info!("spawning WSL shell: {distro} ({shell_path})");
        Ok(cmd)
    }

    fn build_wsl_launch_spec(
        cwd: Option<&str>,
        distro: &str,
        shell_path: &str,
        shell_kind: ShellKind,
        integration: WslShellIntegration,
    ) -> WslLaunchSpec {
        let mut args = vec![
            "-d".to_string(),
            distro.to_string(),
            "--cd".to_string(),
            cwd.filter(|s| !s.is_empty()).unwrap_or("~").to_string(),
            "--exec".to_string(),
        ];
        match (shell_kind, integration) {
            (
                ShellKind::Zsh,
                WslShellIntegration::Zsh {
                    zdotdir,
                    user_zdotdir,
                },
            ) => {
                args.push("env".to_string());
                if let Some(user_zdotdir) = user_zdotdir {
                    args.push(format!("TERAX_USER_ZDOTDIR={user_zdotdir}"));
                }
                args.push(format!("ZDOTDIR={zdotdir}"));
                args.push(shell_path.to_string());
                args.push("-l".to_string());
            }
            (ShellKind::Bash, WslShellIntegration::Bash { rcfile }) => {
                args.push(shell_path.to_string());
                args.push("--rcfile".to_string());
                args.push(rcfile);
                args.push("-i".to_string());
            }
            (ShellKind::Fish, WslShellIntegration::Fish) => {
                args.push("env".to_string());
                args.push("TERAX_TERMINAL=1".to_string());
                args.push("fish_features=no-mark-prompt".to_string());
                args.push(shell_path.to_string());
                args.push("-i".to_string());
                args.push("-C".to_string());
                args.push(super::FISH_REINSTALL_PROMPT.to_string());
            }
            (ShellKind::Zsh, WslShellIntegration::None) => {
                args.push(shell_path.to_string());
                args.push("-l".to_string());
            }
            (ShellKind::Bash, WslShellIntegration::None)
            | (ShellKind::Fish, WslShellIntegration::None) => {
                args.push(shell_path.to_string());
                args.push("-i".to_string());
            }
            (ShellKind::Other, _) => args.push(shell_path.to_string()),
            _ => {
                args.push(shell_path.to_string());
            }
        }
        WslLaunchSpec { args }
    }

    fn probe_wsl_zdotdir(distro: &str, shell_path: &str) -> Result<String, String> {
        let out = crate::modules::workspace::wsl_exec_capture(
            distro,
            shell_path,
            &["-c", r#"printf %s "${ZDOTDIR:-$HOME}""#],
        )?;
        Ok(crate::modules::workspace::normalize_wsl_value(out, ""))
    }

    fn prepare_wsl_integration_dir(distro: &str, shell: &str) -> Result<(String, PathBuf), String> {
        let home = crate::modules::workspace::wsl_home(distro.to_string())?;
        let linux_dir = format!(
            "{}/.cache/terax/shell-integration/{shell}",
            home.trim_end_matches('/')
        );
        let unc_dir = crate::modules::workspace::wsl_path_to_unc(distro, &linux_dir);
        fs::create_dir_all(&unc_dir).map_err(|e| format!("create {}: {e}", unc_dir.display()))?;
        Ok((linux_dir, unc_dir))
    }

    fn normalize_script(content: &str) -> String {
        content.replace("\r\n", "\n")
    }

    fn prepare_wsl_zdotdir(distro: &str) -> Result<String, String> {
        let (linux_dir, unc_dir) = prepare_wsl_integration_dir(distro, "zsh")?;
        write_if_changed(
            &unc_dir.join(".zshenv"),
            &normalize_script(super::zshenv_script()),
        )?;
        write_if_changed(
            &unc_dir.join(".zprofile"),
            &normalize_script(super::zprofile_script()),
        )?;
        write_if_changed(
            &unc_dir.join(".zshrc"),
            &normalize_script(super::zshrc_script()),
        )?;
        write_if_changed(
            &unc_dir.join(".zlogin"),
            &normalize_script(super::zlogin_script()),
        )?;
        Ok(linux_dir)
    }

    fn prepare_wsl_bash_rcfile(distro: &str) -> Result<String, String> {
        let (linux_dir, _unc_dir) = prepare_wsl_integration_dir(distro, "bash")?;
        let linux_rc = format!("{linux_dir}/bashrc");
        let unc_file = crate::modules::workspace::wsl_path_to_unc(distro, &linux_rc);
        let content = normalize_script(super::bashrc_script());
        write_if_changed(&unc_file, &content)?;
        Ok(linux_rc)
    }

    fn prepare_wsl_fish_conf_d(distro: &str) -> Result<(), String> {
        let home = crate::modules::workspace::wsl_home(distro.to_string())?;
        let linux_dir = format!("{}/.config/fish/conf.d", home.trim_end_matches('/'));
        let unc_dir = crate::modules::workspace::wsl_path_to_unc(distro, &linux_dir);
        fs::create_dir_all(&unc_dir).map_err(|e| format!("create {}: {e}", unc_dir.display()))?;
        let unc_file = unc_dir.join("terax.fish");
        let content = normalize_script(super::fish_init_script());
        write_if_changed(&unc_file, &content)?;
        Ok(())
    }

    fn integration_root() -> Result<PathBuf, String> {
        let home = dirs::home_dir().ok_or_else(|| "could not resolve home dir".to_string())?;
        let root = home.join(".cache").join("terax").join("shell-integration");
        fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        Ok(root)
    }

    fn prepare_ps_profile() -> Result<PathBuf, String> {
        let dir = integration_root()?.join("powershell");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let file = dir.join("profile.ps1");
        write_if_changed(&file, PROFILE_PS1)?;
        Ok(file)
    }

    fn prepare_bash_rcfile() -> Result<PathBuf, String> {
        let dir = integration_root()?.join("bash");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let rc = dir.join("bashrc");
        let script = [
            super::bashrc_script(),
            include_str!("scripts/claude-images.sh"),
        ]
        .join("\n");
        write_if_changed(&rc, &normalize_script(&script))?;
        Ok(rc)
    }

    pub fn list_shells() -> Vec<super::ShellInfo> {
        fn add(out: &mut Vec<super::ShellInfo>, name: &str, path: PathBuf, integrated: bool) {
            if path.is_file() {
                out.push(super::ShellInfo {
                    name: name.to_string(),
                    path: path.to_string_lossy().into_owned(),
                    integrated,
                });
            }
        }

        let mut out = Vec::new();
        if let Some(p) = super::which_in_path("pwsh.exe") {
            add(&mut out, "PowerShell", p, true);
        } else if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            add(
                &mut out,
                "PowerShell",
                pf.join("PowerShell").join("7").join("pwsh.exe"),
                true,
            );
        }
        let system32 = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32");
        add(
            &mut out,
            "Windows PowerShell",
            system32
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
            true,
        );
        add(&mut out, "Command Prompt", system32.join("cmd.exe"), false);
        if let Some(p) = git_bash_path() {
            add(&mut out, "Git Bash", p, true);
        }
        out
    }

    fn git_bash_path() -> Option<PathBuf> {
        // Git for Windows install locations only. A bash.exe on PATH is usually
        // the WSL launcher in System32, which is the separate WSL switcher.
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(base) = std::env::var_os(var).map(PathBuf::from) {
                for rel in [
                    r"Git\bin\bash.exe",
                    r"Git\usr\bin\bash.exe",
                    r"Programs\Git\bin\bash.exe",
                ] {
                    let candidate = base.join(rel);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn builds_wsl_zsh_launch_spec_with_env_and_login() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/zsh",
                ShellKind::Zsh,
                WslShellIntegration::Zsh {
                    zdotdir: "/home/vinicios/.cache/terax/shell-integration/zsh".into(),
                    user_zdotdir: None,
                },
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "env".to_string(),
                    "ZDOTDIR=/home/vinicios/.cache/terax/shell-integration/zsh".to_string(),
                    "/usr/bin/zsh".to_string(),
                    "-l".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_zsh_launch_spec_with_user_zdotdir_probe() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/zsh",
                ShellKind::Zsh,
                WslShellIntegration::Zsh {
                    zdotdir: "/home/vinicios/.cache/terax/shell-integration/zsh".into(),
                    user_zdotdir: Some("/home/vinicios/.config/zsh".into()),
                },
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "env".to_string(),
                    "TERAX_USER_ZDOTDIR=/home/vinicios/.config/zsh".to_string(),
                    "ZDOTDIR=/home/vinicios/.cache/terax/shell-integration/zsh".to_string(),
                    "/usr/bin/zsh".to_string(),
                    "-l".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_zsh_launch_spec_without_integration_still_uses_login_shell() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/zsh",
                ShellKind::Zsh,
                WslShellIntegration::None,
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "/usr/bin/zsh".to_string(),
                    "-l".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_bash_launch_spec_with_rcfile() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/bin/bash",
                ShellKind::Bash,
                WslShellIntegration::Bash {
                    rcfile: "/home/vinicios/.cache/terax/shell-integration/bash/bashrc".into(),
                },
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "/bin/bash".to_string(),
                    "--rcfile".to_string(),
                    "/home/vinicios/.cache/terax/shell-integration/bash/bashrc".to_string(),
                    "-i".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_fish_launch_spec_without_init_command() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/fish",
                ShellKind::Fish,
                WslShellIntegration::Fish,
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "env".to_string(),
                    "TERAX_TERMINAL=1".to_string(),
                    "fish_features=no-mark-prompt".to_string(),
                    "/usr/bin/fish".to_string(),
                    "-i".to_string(),
                    "-C".to_string(),
                    super::super::FISH_REINSTALL_PROMPT.to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_other_shell_without_integration() {
            let spec = build_wsl_launch_spec(
                None,
                "Ubuntu",
                "/usr/bin/nu",
                ShellKind::Other,
                WslShellIntegration::None,
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "~".to_string(),
                    "--exec".to_string(),
                    "/usr/bin/nu".to_string(),
                ]
            );
        }
    }
}

/// `PROMPT` for `cmd.exe`, which has no prompt hook but expands `$E` (escape)
/// and `$P` (drive and path) each time it prints one. The OSC 7 it emits ahead
/// of the user's own prompt is what keeps the explorer and breadcrumb on the
/// shell's directory; the path arrives with backslashes and is not escaped, so
/// the frontend reads it leniently.
#[cfg(any(windows, test))]
fn cmd_prompt(host: &str, existing: Option<&str>) -> String {
    const REPORT_CWD: &str = "$E]7;file://";
    let existing = existing.map(str::trim).filter(|p| !p.is_empty());
    if existing.is_some_and(|p| p.contains(REPORT_CWD)) {
        return existing.unwrap_or_default().to_string();
    }
    let host: String = host
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    format!("{REPORT_CWD}{host}/$P$E\\{}", existing.unwrap_or("$P$G"))
}

#[cfg(windows)]
pub fn windows_shell_path() -> PathBuf {
    if let Some(p) = which_in_path("pwsh.exe") {
        return p;
    }

    if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
        let candidate = pf.join("PowerShell").join("7").join("pwsh.exe");
        if candidate.is_file() {
            return candidate;
        }
    }

    let system32 = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32");
    let ps5 = system32
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if ps5.is_file() {
        return ps5;
    }

    system32.join("cmd.exe")
}

#[cfg(windows)]
fn which_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use portable_pty::CommandBuilder;

    use super::{apply_common, cmd_prompt, sanitize_shell_override, ShellControlEnv};

    #[test]
    fn cmd_prompt_reports_the_cwd_before_the_users_own_prompt() {
        assert_eq!(
            cmd_prompt("BOX-1", None),
            "$E]7;file://BOX-1/$P$E\\$P$G".to_string()
        );
        assert_eq!(
            cmd_prompt("BOX-1", Some("  [$P] $G ")),
            "$E]7;file://BOX-1/$P$E\\[$P] $G".to_string()
        );
        assert_eq!(cmd_prompt("", Some("")), "$E]7;file:///$P$E\\$P$G");
    }

    #[test]
    fn cmd_prompt_is_not_stacked_and_keeps_the_host_inert() {
        let once = cmd_prompt("BOX", None);
        assert_eq!(cmd_prompt("BOX", Some(&once)), once);
        // The host is spliced into an escape sequence: nothing but a name survives.
        assert_eq!(
            cmd_prompt("a$E]52;c;x$E\\b", None),
            "$E]7;file://aE52cxEb/$P$E\\$P$G"
        );
    }

    #[test]
    fn rejects_non_enumerated_override() {
        let exe = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(sanitize_shell_override(Some(exe)), None);
    }

    #[test]
    fn empty_or_missing_override_is_none() {
        assert_eq!(sanitize_shell_override(Some("   ".into())), None);
        assert_eq!(sanitize_shell_override(None), None);
    }

    #[test]
    fn common_env_sets_terminal_basics_without_control_context() {
        let mut command = CommandBuilder::new("shell");
        command.env_clear();
        apply_common(&mut command, None, false, None);

        assert_eq!(command.get_env("TERM"), Some(OsStr::new("xterm-256color")));
        assert_eq!(command.get_env("COLORTERM"), Some(OsStr::new("truecolor")));
        assert_eq!(command.get_env("TERAX_TERMINAL"), Some(OsStr::new("1")));
        assert_eq!(command.get_env("TERAX_BLOCKS"), None);
        assert_eq!(command.get_env("TERAX_CONTROL_ADDR"), None);
        assert_eq!(command.get_env("TERAX_CONTROL_TOKEN"), None);
        assert_eq!(command.get_env("TERAX_PANE_ID"), None);
    }

    #[test]
    fn block_mode_follows_the_pane_even_if_the_parent_enabled_it() {
        let mut command = CommandBuilder::new("shell");
        command.env("TERAX_BLOCKS", "1");
        apply_common(&mut command, None, false, None);
        assert_eq!(command.get_env("TERAX_BLOCKS"), None);

        apply_common(&mut command, None, true, None);
        assert_eq!(command.get_env("TERAX_BLOCKS"), Some(OsStr::new("1")));
    }

    #[test]
    fn common_env_includes_authenticated_caller_context() {
        let mut command = CommandBuilder::new("shell");
        let control = ShellControlEnv {
            address: "127.0.0.1:1234".into(),
            token: "secret".into(),
            pane_id: 42,
            cli_path: Some("/app/terax-cli".into()),
            cli_bin_dir: Some(std::path::PathBuf::from("/app/bin")),
        };
        apply_common(&mut command, None, false, Some(&control));

        assert_eq!(
            command.get_env("TERAX_CONTROL_ADDR"),
            Some(OsStr::new("127.0.0.1:1234"))
        );
        assert_eq!(
            command.get_env("TERAX_CONTROL_TOKEN"),
            Some(OsStr::new("secret"))
        );
        assert_eq!(command.get_env("TERAX_PANE_ID"), Some(OsStr::new("42")));
        assert_eq!(
            command.get_env("TERAX_CLI"),
            Some(OsStr::new("/app/terax-cli"))
        );
        assert_eq!(
            command
                .get_env("PATH")
                .and_then(|path| std::env::split_paths(path).next()),
            Some(std::path::PathBuf::from("/app/bin"))
        );
    }
    #[test]
    fn a_resumed_session_finds_the_programs_of_the_persons_shell() {
        let control = ShellControlEnv {
            address: "127.0.0.1:1234".into(),
            token: "secret".into(),
            pane_id: 42,
            cli_path: None,
            cli_bin_dir: Some("/app/bin".into()),
        };
        let path = std::env::join_paths(["/opt/homebrew/bin", "/usr/bin"]).unwrap();
        let env = [
            ("PATH".to_string(), path.into_string().unwrap()),
            ("JAVA_HOME".to_string(), "/java".to_string()),
        ]
        .into();
        for control in [Some(&control), None] {
            let mut command = CommandBuilder::new("claude");
            super::apply_terminal_env(&mut command, &env, control);
            let folders: Vec<_> = std::env::split_paths(command.get_env("PATH").unwrap()).collect();
            let mut expected = vec!["/opt/homebrew/bin".into(), "/usr/bin".into()];
            if control.is_some() {
                expected.insert(0, std::path::PathBuf::from("/app/bin"));
            }
            assert_eq!(folders, expected);
            assert_eq!(command.get_env("JAVA_HOME"), Some(OsStr::new("/java")));
            assert_eq!(command.get_env("TERAX_TERMINAL"), Some(OsStr::new("1")));
        }
    }
    #[test]
    fn foreground_resume_preserves_pane_and_user_switch() {
        let switch = "CLAUDE_CODE_FORCE_TERMINAL_IMAGES";
        for (binary, native, blocker, expected) in [
            ("claude", true, None, Some("1")),
            ("claude", false, None, None),
            ("codex", true, None, None),
            ("claude", true, Some("TMUX"), None),
            ("claude", true, Some("STY"), None),
            ("claude", true, Some("SSH_CONNECTION"), None),
            ("claude", true, Some("ZELLIJ"), None),
            ("claude", true, Some("TERAX_MANAGED_WORKER"), None),
            ("claude", true, Some(switch), Some("0")),
        ] {
            let mut command = CommandBuilder::new(binary);
            command.env_clear();
            command.env("TERAX_PANE_ID", "73");
            command.env("TERAX_CONTROL_TOKEN", "hook");
            if let Some(key) = blocker {
                command.env(key, "0");
            }
            super::resume_images(&mut command, binary, native);
            assert_eq!(command.get_env(switch), expected.map(OsStr::new));
            assert_eq!(command.get_env("TERAX_PANE_ID"), Some(OsStr::new("73")));
            assert_eq!(
                command.get_env("TERAX_CONTROL_TOKEN"),
                Some(OsStr::new("hook"))
            );
        }
    }
    #[test]
    fn resume_rejects_an_arbitrary_program_option_or_extra_argument() {
        let id = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";
        for args in [
            vec!["claude", "attach", "--help"],
            vec!["claude", "attach", "deadc0de", "prompt"],
            vec!["claude", "attach", "deadcofe"],
            vec!["bash", "--remote", "unix://", "resume", id],
            vec!["codex", "--remote", "unix://", "resume", "--help"],
            vec!["codex", "--remote", "unix://", "resume", id, "prompt"],
        ] {
            let argv = args.into_iter().map(String::from).collect();
            assert!(super::agent_command(argv, "/".into(), None, true).is_err());
        }
    }
}
