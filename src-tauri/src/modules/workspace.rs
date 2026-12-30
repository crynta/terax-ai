use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

// Short TTL keeps the auth-check TOCTOU window tight while still coalescing the
// burst of canonicalize calls within a single panel refresh (~100ms).
const CANONICAL_TTL: Duration = Duration::from_secs(1);
const CANONICAL_CACHE_CAP: usize = 256;

struct CanonicalEntry {
    canonical: PathBuf,
    inserted_at: Instant,
}

/// How far a chain of derived roots may nest (a worktree of a worktree's repo).
const MAX_DERIVED_DEPTH: usize = 4;

#[derive(Default)]
pub struct WorkspaceRegistry {
    roots: Mutex<HashSet<PathBuf>>,
    /// Roots that exist only because another authorized root vouches for them
    /// (a linked worktree and its parent repository): child -> parent. They
    /// stop counting the moment they are revoked or the parent is no longer
    /// authorized.
    derived: Mutex<HashMap<PathBuf, PathBuf>>,
    canonical_cache: Mutex<HashMap<PathBuf, CanonicalEntry>>,
}

/// `path` canonicalized when it exists, otherwise its deepest existing ancestor
/// canonicalized with the missing tail re-attached: the form a grant on it was
/// stored under, even though the directory itself is gone.
fn canonical_or_resolved(path: &Path) -> PathBuf {
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    let mut cursor = path;
    loop {
        if let Ok(mut found) = std::fs::canonicalize(cursor) {
            for name in tail.iter().rev() {
                found.push(name);
            }
            return found;
        }
        match (cursor.file_name(), cursor.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                cursor = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// A comparison key for a location: on Windows the verbatim prefix is dropped,
/// both separators are one, and case does not matter (all three are properties
/// of the file system there); elsewhere only a trailing separator is ignored.
/// Pure, with `windows` a parameter, so it is tested on every host.
fn normalize_location(path: &str, windows: bool) -> String {
    if !windows {
        return path.trim_end_matches('/').to_string();
    }
    let stripped = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    };
    stripped
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn covered(
    target: &Path,
    roots: &HashSet<PathBuf>,
    derived: &HashMap<PathBuf, PathBuf>,
    depth: usize,
) -> bool {
    if roots.iter().any(|root| target.starts_with(root)) {
        return true;
    }
    if depth >= MAX_DERIVED_DEPTH {
        return false;
    }
    derived.iter().any(|(child, parent)| {
        target.starts_with(child) && covered(parent, roots, derived, depth + 1)
    })
}

impl WorkspaceRegistry {
    pub fn authorize<P: AsRef<Path>>(&self, path: P) -> std::io::Result<PathBuf> {
        let canonical = std::fs::canonicalize(path.as_ref())?;
        let mut set = self.roots.lock().expect("workspace registry poisoned");
        set.insert(canonical.clone());
        Ok(canonical)
    }

    pub(crate) fn containing_root(&self, target: &Path) -> Option<PathBuf> {
        let roots = self.roots.lock().expect("workspace registry poisoned");
        let derived = self.derived.lock().expect("workspace registry poisoned");
        roots
            .iter()
            .chain(derived.keys())
            .filter(|p| target.starts_with(p))
            .max_by_key(|p| p.components().count())
            .cloned()
    }

    pub fn is_authorized(&self, target: &Path) -> bool {
        let set = self.roots.lock().expect("workspace registry poisoned");
        let derived = self.derived.lock().expect("workspace registry poisoned");
        covered(target, &set, &derived, 0)
    }

    /// Authorizes `child` on the strength of `parent`, which must itself be
    /// authorized. Revoking the child (or losing the parent) removes the grant.
    ///
    /// A child that is already authorized, by a root or by a live grant, keeps
    /// what it has: replacing `task -> main` by `task -> task`, as listing the
    /// worktrees from inside the task itself would, leaves a grant whose parent
    /// covers nothing. The checks and the insertion share one critical section.
    pub fn authorize_derived(&self, child: &Path, parent: &Path) -> std::io::Result<PathBuf> {
        let child = std::fs::canonicalize(child)?;
        let parent = std::fs::canonicalize(parent)?;
        let roots = self.roots.lock().expect("workspace registry poisoned");
        let mut derived = self.derived.lock().expect("workspace registry poisoned");
        if !covered(&parent, &roots, &derived, 0) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "parent is not an authorized root",
            ));
        }
        if !covered(&child, &roots, &derived, 0) {
            derived.insert(child.clone(), parent);
        }
        Ok(child)
    }

    /// Drops a derived grant. The path need not exist any more, and may be
    /// spelled differently from the canonical form the grant was stored under
    /// (git prints `C:/Users/x/wt`; the registry holds `\\?\C:\Users\x\wt`).
    pub fn revoke_derived(&self, child: &Path) -> bool {
        let windows = cfg!(windows);
        let wanted: Vec<String> = [child.to_path_buf(), canonical_or_resolved(child)]
            .iter()
            .map(|p| normalize_location(&p.to_string_lossy(), windows))
            .collect();
        let mut derived = self.derived.lock().expect("workspace registry poisoned");
        let before = derived.len();
        derived.retain(|key, _| {
            !wanted.contains(&normalize_location(&key.to_string_lossy(), windows))
        });
        derived.len() != before
    }

    pub fn canonicalize_cached<P: AsRef<Path>>(&self, path: P) -> std::io::Result<PathBuf> {
        let key = path.as_ref().to_path_buf();
        {
            let cache = self
                .canonical_cache
                .lock()
                .expect("canonical cache poisoned");
            if let Some(entry) = cache.get(&key) {
                if entry.inserted_at.elapsed() < CANONICAL_TTL {
                    return Ok(entry.canonical.clone());
                }
            }
        }
        let canonical = std::fs::canonicalize(&key)?;
        let mut cache = self
            .canonical_cache
            .lock()
            .expect("canonical cache poisoned");
        if cache.len() >= CANONICAL_CACHE_CAP {
            cache.retain(|_, entry| entry.inserted_at.elapsed() < CANONICAL_TTL);
            if cache.len() >= CANONICAL_CACHE_CAP {
                cache.clear();
            }
        }
        cache.insert(
            key,
            CanonicalEntry {
                canonical: canonical.clone(),
                inserted_at: Instant::now(),
            },
        );
        Ok(canonical)
    }
}

// `None` means "use bootstrapped default". `Some` is canonicalized to defeat
// symlink/`..` traversal and must sit under an authorized root.
pub fn authorize_spawn_cwd(
    registry: &WorkspaceRegistry,
    cwd: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Result<Option<PathBuf>, String> {
    let Some(cwd) = cwd.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let resolved = resolve_path(cwd, workspace);
    let canonical =
        std::fs::canonicalize(&resolved).map_err(|e| format!("cwd not accessible: {e}"))?;
    if !canonical.is_dir() {
        return Err(format!("cwd is not a directory: {}", canonical.display()));
    }
    if !registry.is_authorized(&canonical) {
        return Err(format!(
            "cwd is outside the authorized workspace: {}",
            canonical.display()
        ));
    }
    Ok(Some(canonical))
}

// User-initiated terminal spawn: canonicalize, require a real dir, and register
// it as a root instead of rejecting paths outside existing roots.
pub fn authorize_user_spawn_cwd(
    registry: &WorkspaceRegistry,
    cwd: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Result<Option<PathBuf>, String> {
    let Some(cwd) = cwd.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let resolved = resolve_path(cwd, workspace);
    let canonical =
        std::fs::canonicalize(&resolved).map_err(|e| format!("cwd not accessible: {e}"))?;
    if !canonical.is_dir() {
        return Err(format!("cwd is not a directory: {}", canonical.display()));
    }
    registry.authorize(&canonical).map_err(|e| e.to_string())?;
    Ok(Some(canonical))
}

// A saved cwd can be stale or from another environment (e.g. a Windows path in
// a now-WSL space); the terminal must still open, so fall back to home.
pub fn user_spawn_cwd_or_home(
    registry: &WorkspaceRegistry,
    cwd: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Option<String> {
    let cwd = cwd.map(str::trim).filter(|s| !s.is_empty())?;
    match authorize_user_spawn_cwd(registry, Some(cwd), workspace) {
        Ok(_) => Some(cwd.to_owned()),
        Err(e) => {
            log::warn!("pty cwd {cwd:?} unusable in {workspace:?} ({e}); opening home");
            None
        }
    }
}

pub fn bootstrap_registry(registry: &WorkspaceRegistry) {
    let _ = registry.authorize(resolve_launch_dir());
    if let Some(home) = dirs::home_dir() {
        let _ = registry.authorize(home);
    }
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_authorize(
    app: tauri::AppHandle,
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<String, String> {
    // Canonicalizing touches the disk (possibly a network volume).
    crate::modules::fs::blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let resolved = resolve_path(&path, &workspace);
        let canonical = tauri::Manager::state::<WorkspaceRegistry>(&app)
            .authorize(&resolved)
            .map_err(|e| e.to_string())?;
        Ok(crate::modules::fs::to_canon(&canonical))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_current_dir(app: tauri::AppHandle) -> Result<String, String> {
    crate::modules::fs::blocking(move || {
        let launch = resolve_launch_dir();
        let canonical = tauri::Manager::state::<WorkspaceRegistry>(&app)
            .authorize(&launch)
            .map_err(|e| e.to_string())?;
        Ok(crate::modules::fs::to_canon(&canonical))
    })
    .await
}

// Snapshotted once at app startup so the live `current_dir()` drifting later
// (file dialogs, plugin chdir) can't shift the value seen by IPC or spawn.
static LAUNCH_CWD: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn init_launch_cwd(cli_dir: Option<&str>) {
    LAUNCH_CWD.get_or_init(|| resolve_launch_cwd(cli_dir, std::env::current_dir().ok()));
}

fn resolve_launch_cwd(cli_dir: Option<&str>, env_cwd: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = cli_dir {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    env_cwd.filter(|p| is_usable_launch_dir(p))
}

pub fn launch_cwd_snapshot() -> Option<PathBuf> {
    LAUNCH_CWD.get().and_then(|o| o.clone())
}

pub(super) fn resolve_launch_dir() -> PathBuf {
    if let Some(cwd) = launch_cwd_snapshot() {
        return cwd;
    }
    if let Some(cwd) = std::env::current_dir()
        .ok()
        .filter(|p| is_usable_launch_dir(p))
    {
        return cwd;
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

fn is_usable_launch_dir(path: &Path) -> bool {
    if !path.is_dir() || path == Path::new("/") {
        return false;
    }
    if is_executable_dir(path) {
        return false;
    }
    let s = path.to_string_lossy();
    if s.contains(".app/Contents/") {
        return false;
    }
    // The AppImage mount (/tmp/.mount_*) is not a real working directory.
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPDIR").is_some_and(|appdir| path.starts_with(&appdir)) {
        return false;
    }
    if cfg!(debug_assertions) && path.file_name().and_then(|s| s.to_str()) == Some("src-tauri") {
        return false;
    }
    true
}

fn is_executable_dir(path: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(exe_dir) = exe.parent() else {
        return false;
    };
    match (std::fs::canonicalize(path), std::fs::canonicalize(exe_dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(target_os = "linux")]
const APPIMAGE_PATH_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "PATH",
    "XDG_DATA_DIRS",
    "GST_PLUGIN_SYSTEM_PATH",
    "GST_PLUGIN_SYSTEM_PATH_1_0",
    "GST_PLUGIN_PATH",
    "GI_TYPELIB_PATH",
    "GDK_PIXBUF_MODULEDIR",
    "GIO_MODULE_DIR",
    "GSETTINGS_SCHEMA_DIR",
];

#[cfg(target_os = "linux")]
const APPIMAGE_VALUE_VARS: &[&str] = &[
    "GDK_PIXBUF_MODULE_FILE",
    "LD_PRELOAD",
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
];

#[cfg(target_os = "linux")]
const APPIMAGE_MARKER_VARS: &[&str] = &["APPDIR", "APPIMAGE", "ARGV0"];

pub fn appimage_env_overrides() -> Vec<(&'static str, Option<OsString>)> {
    #[cfg(target_os = "linux")]
    {
        let Some(appdir) = std::env::var_os("APPDIR") else {
            return Vec::new();
        };
        compute_appimage_env_overrides(Path::new(&appdir), |k| std::env::var_os(k))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "linux")]
fn compute_appimage_env_overrides(
    appdir: &Path,
    read: impl Fn(&str) -> Option<OsString>,
) -> Vec<(&'static str, Option<OsString>)> {
    let mut out = Vec::new();

    for &key in APPIMAGE_PATH_VARS {
        let Some(val) = read(key) else { continue };
        let original: Vec<PathBuf> = std::env::split_paths(&val).collect();
        let kept: Vec<PathBuf> = original
            .iter()
            .filter(|p| !p.as_os_str().is_empty() && !p.starts_with(appdir))
            .cloned()
            .collect();
        if kept.len() == original.len() {
            continue; // nothing AppImage-injected; leave as-is
        }
        match std::env::join_paths(&kept) {
            Ok(joined) if !kept.is_empty() => out.push((key, Some(joined))),
            _ => out.push((key, None)),
        }
    }

    for &key in APPIMAGE_VALUE_VARS {
        if read(key).is_some_and(|v| Path::new(&v).starts_with(appdir)) {
            out.push((key, None));
        }
    }

    for &key in APPIMAGE_MARKER_VARS {
        if read(key).is_some() {
            out.push((key, None));
        }
    }

    out
}

pub use terax_state::workspace::WorkspaceEnv;

#[derive(Clone, Debug, Serialize, specta::Type)]
pub struct WslDistro {
    pub name: String,
    pub default: bool,
    pub running: bool,
}

#[cfg(windows)]
pub fn resolve_path(path: &str, workspace: &WorkspaceEnv) -> PathBuf {
    match workspace {
        WorkspaceEnv::Local => PathBuf::from(path),
        WorkspaceEnv::Wsl { distro } => wsl_path_to_host(distro, path),
    }
}

#[cfg(not(windows))]
pub fn resolve_path(path: &str, _workspace: &WorkspaceEnv) -> PathBuf {
    PathBuf::from(path)
}

/// True for WSL distro names safe to splice into a UNC path. Real WSL distros
/// are alphanumeric with `.`, `_`, `-` separators (e.g. `Ubuntu-22.04`). Reject
/// anything that could traverse out of the `\\wsl.localhost\<distro>\` prefix
/// (`..`, `\`, `/`, `:`, `?`, `*`, control bytes) or empty names.
#[cfg(any(windows, test))]
fn is_safe_distro_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    if name == "." || name == ".." || name.starts_with('.') {
        return false;
    }
    name.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
        && !name.contains("..")
}

#[cfg(windows)]
pub(crate) fn validate_wsl_distro_name(distro: &str) -> Result<(), String> {
    if is_safe_distro_name(distro) {
        Ok(())
    } else {
        Err(format!("unsafe WSL distro name: {distro}"))
    }
}

#[cfg(windows)]
pub(crate) fn wsl_drvfs_to_windows(path: &str) -> Option<PathBuf> {
    let normalized = path.replace('\\', "/");
    let rest = normalized.strip_prefix("/mnt/")?;
    let mut parts = rest.splitn(2, '/');
    let drive = parts.next()?;
    if drive.len() != 1 {
        return None;
    }
    let drive = drive.chars().next()?;
    if !drive.is_ascii_alphabetic() {
        return None;
    }
    let suffix = parts.next().unwrap_or("").replace('/', "\\");
    let mut host = format!("{}:\\", drive.to_ascii_uppercase());
    if !suffix.is_empty() {
        host.push_str(&suffix);
    }
    Some(PathBuf::from(host))
}

#[cfg(windows)]
pub fn wsl_path_to_unc(distro: &str, path: &str) -> PathBuf {
    // Defense-in-depth: refuse to construct a UNC path with a distro name that
    // could escape the WSL share root via `..`, `\`, or other path metachars.
    // Returns a clearly-invalid path that downstream `is_dir()`/`metadata()`
    // checks will reject. The webview's distro list comes from `wsl.exe --list`
    // and is normally trustworthy, but a locally-registered malicious distro
    // can name itself with traversal characters; this filter blocks that.
    if !is_safe_distro_name(distro) {
        return PathBuf::from(r"\\wsl.localhost\__terax_invalid_distro__");
    }
    let normalized = path.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    let primary = PathBuf::from(format!(
        r"\\wsl.localhost\{}\{}",
        distro,
        trimmed.replace('/', r"\")
    ));
    if primary.exists() {
        return primary;
    }
    PathBuf::from(format!(r"\\wsl$\{}\{}", distro, trimmed.replace('/', r"\")))
}

#[cfg(windows)]
pub fn wsl_path_to_host(distro: &str, path: &str) -> PathBuf {
    // `/mnt/<drive>` is drvfs-backed Windows storage. Accessing it through the
    // WSL UNC share can return "Access is denied" on Windows even though the
    // same path is readable inside WSL. Use the native drive path instead.
    wsl_drvfs_to_windows(path).unwrap_or_else(|| wsl_path_to_unc(distro, path))
}

#[cfg(any(windows, test))]
pub fn decode_command_output(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if !bytes.as_chunks::<2>().0.iter().any(|pair| pair[1] == 0) {
            return text.to_owned();
        }
    }
    if bytes.starts_with(&[0xff, 0xfe]) || looks_utf16le(bytes) {
        let start = if bytes.starts_with(&[0xff, 0xfe]) {
            2
        } else {
            0
        };
        let (pairs, _) = bytes[start..].as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(any(windows, test))]
fn looks_utf16le(bytes: &[u8]) -> bool {
    let (pairs, tail) = bytes.as_chunks::<2>();
    if pairs.is_empty() || !tail.is_empty() {
        return false;
    }
    if pairs.iter().filter(|pair| pair[1] == 0).count() * 2 >= pairs.len() {
        return true;
    }
    let control_high = pairs
        .iter()
        .filter(|pair| pair[1].is_ascii_control() && !pair[1].is_ascii_whitespace())
        .count();
    if std::str::from_utf8(bytes).is_ok() && control_high * 2 <= pairs.len() {
        return false;
    }
    char::decode_utf16(pairs.iter().copied().map(u16::from_le_bytes))
        .all(|unit| unit.is_ok_and(|ch| !ch.is_control() || matches!(ch, '\r' | '\n' | '\t')))
}

#[cfg(windows)]
fn run_wsl(args: &[&str]) -> Result<Vec<u8>, String> {
    use crate::modules::proc::capture;
    use std::process::{Command, Stdio};

    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or("Cannot locate the Windows system directory.")?;
    let mut cmd = Command::new(root.join("System32").join("wsl.exe"));
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::modules::proc::hide_console(&mut cmd);
    let out = capture::run(
        &mut cmd,
        Duration::from_secs(5),
        capture::Limits {
            stdout: 256 * 1024,
            stderr: 16 * 1024,
            stop_on_stdout_cap: true,
        },
    )
    .map_err(|_| "Cannot run WSL. Check that it is installed.")?;
    listing_output(out)
}

#[cfg(any(windows, test))]
fn listing_output(out: crate::modules::proc::capture::Captured) -> Result<Vec<u8>, String> {
    if out.timed_out {
        return Err("WSL took too long to list distributions.".into());
    }
    if out.exit_code != Some(0) || out.stdout_truncated || out.stderr_truncated {
        return Err("WSL could not return a complete distribution list.".into());
    }
    Ok(out.stdout)
}

#[cfg(windows)]
pub(crate) fn wsl_exec_capture(
    distro: &str,
    program: &str,
    args: &[&str],
) -> Result<String, String> {
    validate_wsl_distro_name(distro)?;
    let mut cmd = std::process::Command::new("wsl.exe");
    cmd.arg("-d")
        .arg(distro)
        .arg("--exec")
        .arg(program)
        .args(args);
    crate::modules::proc::hide_console(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let stderr = decode_command_output(&out.stderr);
        return Err(stderr.trim().to_string());
    }
    Ok(decode_command_output(&out.stdout))
}

#[cfg(windows)]
fn run_wsl_sh(distro: &str, script: &str) -> Result<String, String> {
    // Probe helpers must avoid login-shell startup files. User `.profile`
    // output on stdout would corrupt the parsed value (`$HOME`, login shell).
    wsl_exec_capture(distro, "sh", &["-c", script])
}

#[cfg(windows)]
pub(crate) fn normalize_wsl_value(output: String, fallback: &str) -> String {
    let value = output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

#[cfg(any(windows, test))]
const INVALID_LISTING: &str =
    "The WSL distribution list is invalid or changed. Refresh and try again.";

#[cfg(any(windows, test))]
fn decode_listing(bytes: &[u8]) -> Result<String, String> {
    let text = if let Some(body) = bytes
        .strip_prefix(b"\xff\xfe")
        .or_else(|| looks_utf16le(bytes).then_some(bytes))
    {
        let (pairs, tail) = body.as_chunks::<2>();
        if !tail.is_empty() {
            return Err(INVALID_LISTING.into());
        }
        char::decode_utf16(pairs.iter().copied().map(u16::from_le_bytes))
            .collect::<Result<String, _>>()
            .map_err(|_| INVALID_LISTING)?
    } else {
        std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .map_err(|_| INVALID_LISTING)?
            .to_owned()
    };
    if text.lines().any(|line| line.chars().any(char::is_control)) {
        return Err(INVALID_LISTING.into());
    }
    Ok(text)
}

#[cfg(any(windows, test))]
fn distro_names(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for name in decode_listing(bytes)?.lines() {
        if name.is_empty() || name.trim() != name || !seen.insert(name.to_ascii_lowercase()) {
            return Err(INVALID_LISTING.into());
        }
        names.push(name.to_owned());
    }
    Ok(names)
}

#[cfg(any(windows, test))]
fn distro_catalog(
    run: &impl Fn(&[&str]) -> Result<Vec<u8>, String>,
) -> Result<(Vec<String>, Option<String>), String> {
    let names = distro_names(&run(&["--list", "--all", "--quiet"])?)?;
    if names.is_empty() {
        return Ok((names, None));
    }

    let table = decode_listing(&run(&["--list", "--verbose"])?)?;
    let mut rows = table.lines();
    let header = rows.next().ok_or(INVALID_LISTING)?;
    if header.trim().is_empty() || header.contains('*') {
        return Err(INVALID_LISTING.into());
    }
    let mut unmatched: HashSet<_> = names.iter().map(String::as_str).collect();
    let mut default = None;
    for row in rows {
        let row = row.trim_matches(' ');
        let marked = row.strip_prefix("* ");
        let entry = marked.unwrap_or(row).trim_start_matches(' ');
        let (label, version) = entry.rsplit_once(' ').ok_or(INVALID_LISTING)?;
        let (name, _) = label
            .trim_end_matches(' ')
            .rsplit_once("  ")
            .ok_or(INVALID_LISTING)?;
        let name = name.trim_end_matches(' ');
        if !version.bytes().all(|b| b.is_ascii_digit()) || !unmatched.remove(name) {
            return Err(INVALID_LISTING.into());
        }
        if marked.is_some() && default.replace(name.to_owned()).is_some() {
            return Err(INVALID_LISTING.into());
        }
    }
    if !unmatched.is_empty() {
        return Err(INVALID_LISTING.into());
    }
    Ok((names, default.filter(|name| is_safe_distro_name(name))))
}

#[cfg(any(windows, test))]
fn list_distros(
    run: impl Fn(&[&str]) -> Result<Vec<u8>, String>,
) -> Result<Vec<WslDistro>, String> {
    let (names, default) = distro_catalog(&run)?;
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut running: HashSet<_> = distro_names(&run(&["--list", "--running", "--quiet"])?)?
        .into_iter()
        .collect();
    let distros = names
        .into_iter()
        .map(|name| WslDistro {
            default: default.as_ref() == Some(&name),
            running: running.remove(&name),
            name,
        })
        // Match every registered name before hiding unsupported shares.
        .filter(|distro| is_safe_distro_name(&distro.name))
        .collect();
    if !running.is_empty() {
        return Err(INVALID_LISTING.into());
    }
    Ok(distros)
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_list_distros() -> Result<Vec<WslDistro>, String> {
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(|| list_distros(run_wsl))
            .await
            .map_err(|e| e.to_string())?
    }
}

#[cfg(any(windows, test))]
fn default_distro(
    run: impl Fn(&[&str]) -> Result<Vec<u8>, String>,
) -> Result<Option<String>, String> {
    distro_catalog(&run).map(|(_, default)| default)
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_default_distro() -> Result<Option<String>, String> {
    #[cfg(not(windows))]
    {
        Ok(None)
    }
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(|| default_distro(run_wsl))
            .await
            .map_err(|e| e.to_string())?
    }
}

/// Spawns `wsl.exe` on Windows, so the command wrapper keeps it off the main
/// thread; internal callers are already on the blocking pool.
pub fn wsl_home(distro: String) -> Result<String, String> {
    #[cfg(not(windows))]
    {
        let _ = distro;
        Err("WSL is only available on Windows".into())
    }
    #[cfg(windows)]
    {
        let out = run_wsl_sh(&distro, "printf %s \"$HOME\"")?;
        let home = normalize_wsl_value(out, "");
        if home.is_empty() {
            Err(format!("could not resolve WSL home for {distro}"))
        } else {
            Ok(home)
        }
    }
}

/// IPC entry points whose names are fixed by the frontend but whose blocking
/// counterparts are also called synchronously from the PTY spawn path.
pub mod ipc {
    #[tauri::command]
    #[specta::specta]
    pub async fn wsl_home(distro: String) -> Result<String, String> {
        crate::modules::fs::blocking(move || super::wsl_home(distro)).await
    }
}

#[cfg(windows)]
pub fn wsl_login_shell(distro: String) -> Result<String, String> {
    const SCRIPT: &str = r#"uid="$(id -u 2>/dev/null || printf '')"
entry=''
if [ -n "$uid" ] && command -v getent >/dev/null 2>&1; then
  entry="$(getent passwd "$uid" 2>/dev/null || true)"
fi
if [ -z "$entry" ] && [ -n "$uid" ] && [ -r /etc/passwd ]; then
  entry="$(awk -F: -v u="$uid" '$3 == u { print; exit }' /etc/passwd 2>/dev/null)"
fi
shell=''
if [ -n "$entry" ]; then
  shell="${entry##*:}"
fi
if [ -z "$shell" ] && [ -n "$SHELL" ]; then
  shell="$SHELL"
fi
if [ -z "$shell" ]; then
  shell=/bin/sh
fi
printf %s "$shell""#;

    let out = run_wsl_sh(&distro, SCRIPT)?;
    Ok(normalize_wsl_value(out, "/bin/sh"))
}

#[cfg(test)]
mod distro_tests {
    use super::*;

    fn listing<'a>(
        names: &'a [u8],
        running: &'a [u8],
        verbose: &'a [u8],
    ) -> impl Fn(&[&str]) -> Result<Vec<u8>, String> + 'a {
        move |args| {
            let bytes = match args {
                ["--list", "--all", "--quiet"] => names,
                ["--list", "--running", "--quiet"] => running,
                ["--list", "--verbose"] => verbose,
                _ => panic!("unexpected WSL invocation"),
            };
            Ok(bytes.to_vec())
        }
    }

    #[test]
    fn localized_listings_keep_exact_names_and_independent_running_state() {
        let verbose = "  NOM             ÉTAT               VERSION\r\n\
                       * Dev  Team       En cours           2\r\n\
                         Dev             Arrêté             1\r\n\
                         Dev Team        Non démarré        2\r\n";
        let utf16 = |s: &str| {
            s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let names = "Dev\r\nDev Team\r\nDev  Team\r\n";
        let running = "Dev  Team\r\n";
        for (all, active, table) in [
            (utf16(names), utf16(running), utf16(verbose)),
            (
                names.as_bytes().to_vec(),
                running.as_bytes().to_vec(),
                verbose.as_bytes().to_vec(),
            ),
        ] {
            let distros = list_distros(listing(&all, &active, &table)).unwrap();
            let rows: Vec<_> = distros
                .iter()
                .map(|d| (d.name.as_str(), d.running, d.default))
                .collect();
            assert_eq!(
                rows,
                [
                    ("Dev", false, false),
                    ("Dev Team", false, false),
                    ("Dev  Team", true, true)
                ]
            );
        }
    }

    #[test]
    fn a_distribution_being_exported_does_not_hide_a_running_one() {
        let rows = list_distros(|args| match args {
            ["--list", "--quiet"] | ["--list", "--running", "--quiet"] => Ok(b"Dev\n".to_vec()),
            ["--list", "--all", "--quiet"] => Ok(b"Dev\nBackup\n".to_vec()),
            ["--list", "--verbose"] => Ok(
                b"NAME STATE VERSION\n* Dev     Running    2\n  Backup    Exporting   2\n".to_vec(),
            ),
            _ => panic!("unexpected WSL invocation"),
        })
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].running && rows[0].default);
        assert!(!rows[1].running && !rows[1].default);
    }

    #[test]
    fn a_missing_default_marker_does_not_select_the_first_distro() {
        let query = listing(
            b"Dev\n",
            b"",
            b"NAME STATE VERSION\n  Dev    Stopped    2\n",
        );
        assert_eq!(default_distro(query).unwrap(), None);
    }

    #[test]
    fn default_lookup_accepts_boms_and_skips_the_running_query() {
        let table = "\u{feff}NOM ÉTAT VERSION\r\n* Dev  Team    En cours    2    \r\n";
        let result = default_distro(|args| match args {
            ["--list", "--all", "--quiet"] => Ok(b"\xef\xbb\xbfDev  Team\r\n".to_vec()),
            ["--list", "--verbose"] => {
                Ok(table.encode_utf16().flat_map(u16::to_le_bytes).collect())
            }
            _ => panic!("unexpected WSL invocation"),
        });
        assert_eq!(result.unwrap().as_deref(), Some("Dev  Team"));
    }

    #[test]
    fn incomplete_native_commands_never_publish_partial_output_or_diagnostics() {
        use crate::modules::proc::capture::Captured;

        for (exit_code, timed_out, stdout_truncated, stderr_truncated) in [
            (None, false, false, false),
            (Some(1), false, false, false),
            (Some(0), true, false, false),
            (Some(0), false, true, false),
            (Some(0), false, false, true),
        ] {
            let error = listing_output(Captured {
                stdout: b"Partial\n".to_vec(),
                stderr: b"private diagnostic".to_vec(),
                exit_code,
                timed_out,
                stdout_truncated,
                stderr_truncated,
            })
            .unwrap_err();
            assert!(!error.contains("Partial") && !error.contains("private diagnostic"));
        }
    }

    #[test]
    fn unsupported_share_names_do_not_hide_other_distributions() {
        let names = b"Dev\nDev+Tools\n";
        let table = b"NAME STATE VERSION\n* Dev  Running  2\n  Dev+Tools  Running  2\n";
        let rows = list_distros(listing(names, names, table)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Dev");
        assert!(rows[0].running && rows[0].default);
        assert_eq!(
            default_distro(listing(names, names, table))
                .unwrap()
                .as_deref(),
            Some("Dev")
        );

        let table = b"NAME STATE VERSION\n  Dev  Running  2\n* Dev+Tools  Stopped  2\n";
        let rows = list_distros(listing(names, b"Dev\n", table)).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].default);
        assert_eq!(default_distro(listing(names, b"", table)).unwrap(), None);
        assert!(list_distros(listing(names, b"Other+Tools\n", table)).is_err());
    }

    #[test]
    fn inconsistent_or_unsafe_listings_do_not_publish_guesses() {
        let header = "NAME STATE VERSION\n";
        for (names, running, table) in [
            ("Dev\n", "Other\n", "* Dev   Running  2\n"),
            ("Dev\n", "", "* Other  Stopped  2\n"),
            (
                "Dev\nDev Team\n",
                "",
                "* Dev  Stopped  2\n* Dev Team  Stopped  2\n",
            ),
            (
                "Dev\nDev Team\n",
                "",
                "* Dev Team  Stopped  2\n  Dev Team  Stopped  2\n",
            ),
            ("Dev\nDev Team\n", "", "* Dev Team  Stopped  2\n"),
            ("Dev\ndev\n", "", "* Dev  Stopped  1\n  dev  Stopped  2\n"),
            ("Dev\tTeam\n", "", "* Dev\tTeam  Stopped  2\n"),
            ("Dev \n", "", "* Dev   Stopped  2\n"),
            (" Dev\n", "", "* Dev   Stopped  2\n"),
            ("Dev\n", "", "* Dev  Team   Stopped  2\n"),
            ("Dev\n", "", "* Dev   En\u{85}cours  2\n"),
            ("Dev\n", "Dev\nDev\n", "* Dev  Running  2\n"),
            ("Dev\n", "", "* Dev  Stopped\n"),
        ] {
            let table = format!("{header}{table}");
            assert!(list_distros(listing(
                names.as_bytes(),
                running.as_bytes(),
                table.as_bytes()
            ))
            .is_err());
        }
    }

    #[test]
    fn failed_running_query_is_not_a_stopped_distribution() {
        let query = listing(
            b"Dev\n",
            b"",
            b"NAME STATE VERSION\n* Dev    Stopped    2\n",
        );
        let result = list_distros(|args| match args {
            ["--list", "--running", "--quiet"] => Err("unavailable".into()),
            _ => query(args),
        });
        assert!(result.is_err());
    }

    #[test]
    fn a_successful_empty_list_needs_no_more_queries() {
        let query = |args: &[&str]| match args {
            ["--list", "--all", "--quiet"] => Ok(Vec::new()),
            _ => Err("unexpected query".into()),
        };
        assert!(list_distros(query).unwrap().is_empty());
        assert_eq!(default_distro(query).unwrap(), None);
    }

    #[test]
    fn truncated_or_invalid_native_list_output_is_rejected() {
        let table = b"NAME STATE VERSION\n* Dev    Stopped    2\n";
        for bad in [
            b"\xff\xfeD\x00e\x00v".as_slice(),
            b"\xff\xfe\x00\xd8",
            b"\xff\xff",
        ] {
            assert!(list_distros(listing(bad, b"", table)).is_err());
            assert!(list_distros(listing(b"Dev\n", b"", bad)).is_err());
        }
    }

    #[test]
    fn decode_command_output_reads_plain_utf8() {
        assert_eq!(decode_command_output(b"hello world"), "hello world");
    }

    #[test]
    fn decode_command_output_strips_utf16le_bom() {
        // BOM (FF FE) followed by "hi" as little-endian UTF-16.
        let bytes = [0xff, 0xfe, 0x68, 0x00, 0x69, 0x00];
        assert_eq!(decode_command_output(&bytes), "hi");
    }

    #[test]
    fn decode_command_output_detects_bomless_utf16le() {
        // "test" as little-endian UTF-16, no BOM; the odd-position NULs trip the
        // heuristic.
        let bytes = [0x74, 0x00, 0x65, 0x00, 0x73, 0x00, 0x74, 0x00];
        assert_eq!(decode_command_output(&bytes), "test");
    }

    #[test]
    fn decode_command_output_keeps_ascii_without_nuls_as_utf8() {
        assert_eq!(decode_command_output(b"C:\\Users"), "C:\\Users");
    }

    #[test]
    fn decode_command_output_detects_bomless_non_ascii_utf16le() {
        for text in ["Δοκιμή", "Тест\r\n", "Ω"] {
            let bytes: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert_eq!(decode_command_output(&bytes), text);
        }
    }

    #[test]
    fn ambiguous_output_depends_on_whether_wsl_launched_a_program() {
        for sample in ["Тест", "Тест – Тест"] {
            let bytes: Vec<_> = sample.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert_eq!(decode_listing(&bytes).unwrap(), sample);
        }
        let bytes: Vec<_> = "Тест".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(
            decode_command_output(&bytes),
            std::str::from_utf8(&bytes).unwrap()
        );
    }

    #[test]
    fn decode_command_output_keeps_utf8_text_and_terminal_controls() {
        for text in [
            "Δοκιμή",
            "Тест\r\n",
            "a\nb\n",
            "\x1b[0m",
            "a\x08",
            "\0\x07",
            "\x07\x07",
            "left\u{85}right",
        ] {
            assert_eq!(decode_command_output(text.as_bytes()), text);
        }
    }

    #[test]
    fn incomplete_utf16_and_unpaired_surrogates_do_not_match() {
        assert!(!looks_utf16le(&[0x41, 0, 0x42]));
        assert!(!looks_utf16le(&[0x00, 0xd8, 0xa9, 0x03]));
    }

    #[test]
    fn distro_validator_accepts_real_names() {
        assert!(is_safe_distro_name("Ubuntu"));
        assert!(is_safe_distro_name("Ubuntu-22.04"));
        assert!(is_safe_distro_name("Debian"));
        assert!(is_safe_distro_name("Debian GNU"));
        assert!(is_safe_distro_name("Alpine_3.18"));
        assert!(is_safe_distro_name("openSUSE-Tumbleweed"));
    }

    #[test]
    fn distro_validator_rejects_path_traversal() {
        assert!(!is_safe_distro_name(".."));
        assert!(!is_safe_distro_name("..\\..\\Windows"));
        assert!(!is_safe_distro_name("../foo"));
        assert!(!is_safe_distro_name("foo/bar"));
        assert!(!is_safe_distro_name("foo\\bar"));
        assert!(!is_safe_distro_name("foo..bar"));
    }

    #[test]
    fn distro_validator_rejects_special_chars() {
        assert!(!is_safe_distro_name("foo:bar"));
        assert!(!is_safe_distro_name("foo?bar"));
        assert!(!is_safe_distro_name("foo*bar"));
        assert!(!is_safe_distro_name("foo\0bar"));
        assert!(!is_safe_distro_name(""));
        assert!(!is_safe_distro_name(".hidden"));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn wsl_path_to_unc_blocks_traversal_distro() {
        // Malicious distro name must produce a path that is_dir() will reject,
        // never escape the WSL share root.
        let p = wsl_path_to_unc("..\\..\\..\\Windows", "/etc/passwd");
        let s = p.to_string_lossy();
        assert!(s.contains("__terax_invalid_distro__"), "got: {s}");
        assert!(!s.contains("\\..\\"), "got: {s}");
    }

    #[test]
    fn wsl_path_to_unc_accepts_valid_distro() {
        let p = wsl_path_to_unc("Ubuntu", "/etc/hosts");
        let s = p.to_string_lossy();
        assert!(!s.contains("__terax_invalid_distro__"), "got: {s}");
    }

    #[test]
    fn resolve_path_keeps_local_paths_unchanged() {
        let path = r"C:\Users\vinicios\repo";
        assert_eq!(
            resolve_path(path, &WorkspaceEnv::Local),
            PathBuf::from(path)
        );
    }

    #[test]
    fn resolve_path_uses_the_selected_wsl_share_for_linux_paths() {
        let workspace = WorkspaceEnv::Wsl {
            distro: "Debian GNU".into(),
        };
        let path = resolve_path("/home/dev/mon dépôt", &workspace);
        // The preferred share is available only on some Windows hosts.
        assert!(
            path == Path::new(r"\\wsl.localhost\Debian GNU\home\dev\mon dépôt")
                || path == Path::new(r"\\wsl$\Debian GNU\home\dev\mon dépôt"),
            "got: {path:?}"
        );
    }

    #[test]
    fn resolve_path_uses_native_drives_for_wsl_mounts() {
        let workspace = WorkspaceEnv::Wsl {
            distro: "Ubuntu".into(),
        };
        for (path, expected) in [
            ("/mnt/c", r"C:\"),
            ("/mnt/z/", r"Z:\"),
            (r"\mnt\d\Work\Notes 2026", r"D:\Work\Notes 2026"),
            ("/mnt/C/projets/文書", r"C:\projets\文書"),
        ] {
            assert_eq!(
                resolve_path(path, &workspace),
                Path::new(expected),
                "{path}"
            );
        }
    }

    #[test]
    fn wsl_drvfs_root_maps_to_windows_drive() {
        assert_eq!(wsl_drvfs_to_windows("/mnt/c"), Some(PathBuf::from(r"C:\")));
    }

    #[test]
    fn wsl_drvfs_child_maps_to_windows_drive() {
        assert_eq!(
            wsl_drvfs_to_windows("/mnt/d/Users/vinicios/repo"),
            Some(PathBuf::from(r"D:\Users\vinicios\repo"))
        );
    }

    #[test]
    fn wsl_drvfs_rejects_non_drive_mounts() {
        for path in [
            "/mnt/wsl",
            "/home/vinicios",
            "/mnt/ab/Users/x",
            "/mnt/1/Users/x",
            "/mnt//Users/x",
        ] {
            assert_eq!(wsl_drvfs_to_windows(path), None, "{path}");
        }
    }

    #[test]
    fn distro_validator_limits_names_to_255_bytes() {
        assert!(is_safe_distro_name(&"a".repeat(255)));
        assert!(!is_safe_distro_name(&"a".repeat(256)));
    }

    #[test]
    fn normalize_wsl_value_uses_last_nonempty_line() {
        assert_eq!(
            normalize_wsl_value("banner\n  /bin/zsh \n".into(), "/bin/sh"),
            "/bin/zsh"
        );
    }

    #[test]
    fn normalize_wsl_value_falls_back_when_empty() {
        assert_eq!(normalize_wsl_value(" \n".into(), "/bin/sh"), "/bin/sh");
    }
}

#[cfg(test)]
#[path = "tests/workspace_auth.rs"]
mod auth_tests;

#[cfg(all(test, target_os = "linux"))]
mod appimage_tests {
    use super::*;
    use std::collections::HashMap;

    fn reader(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), OsString::from(v)))
            .collect();
        move |k: &str| map.get(k).cloned()
    }

    fn find<'a>(
        out: &'a [(&'static str, Option<OsString>)],
        key: &str,
    ) -> Option<&'a Option<OsString>> {
        out.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    #[test]
    fn strips_appdir_from_path_lists_and_unsets_when_empty() {
        let appdir = Path::new("/tmp/.mount_Terax_X");
        let env = reader(&[
            ("LD_LIBRARY_PATH", "/tmp/.mount_Terax_X/usr/lib:/usr/lib"),
            ("PATH", "/tmp/.mount_Terax_X/usr/bin:/usr/bin:/bin"),
            (
                "GST_PLUGIN_SYSTEM_PATH",
                "/tmp/.mount_Terax_X/usr/lib/gstreamer-1.0",
            ),
            ("APPDIR", "/tmp/.mount_Terax_X"),
        ]);
        let out = compute_appimage_env_overrides(appdir, env);

        assert_eq!(
            find(&out, "LD_LIBRARY_PATH"),
            Some(&Some(OsString::from("/usr/lib")))
        );
        assert_eq!(
            find(&out, "PATH"),
            Some(&Some(OsString::from("/usr/bin:/bin")))
        );
        // Only an APPDIR entry, so the var is removed entirely.
        assert_eq!(find(&out, "GST_PLUGIN_SYSTEM_PATH"), Some(&None));
        assert_eq!(find(&out, "APPDIR"), Some(&None));
    }

    #[test]
    fn leaves_untouched_vars_alone() {
        let appdir = Path::new("/tmp/.mount_Terax_X");
        let env = reader(&[
            ("LD_LIBRARY_PATH", "/usr/lib:/usr/local/lib"),
            ("LD_PRELOAD", "/home/u/my.so"),
        ]);
        let out = compute_appimage_env_overrides(appdir, env);

        // No APPDIR component => no override emitted for these.
        assert!(find(&out, "LD_LIBRARY_PATH").is_none());
        assert!(find(&out, "LD_PRELOAD").is_none());
    }

    #[test]
    fn unsets_value_vars_only_when_pointing_into_appdir() {
        let appdir = Path::new("/tmp/.mount_Terax_X");
        let into = reader(&[("LD_PRELOAD", "/tmp/.mount_Terax_X/usr/lib/x.so")]);
        assert_eq!(
            find(&compute_appimage_env_overrides(appdir, into), "LD_PRELOAD"),
            Some(&None)
        );

        let outside = reader(&[("FONTCONFIG_FILE", "/etc/fonts/fonts.conf")]);
        assert!(find(
            &compute_appimage_env_overrides(appdir, outside),
            "FONTCONFIG_FILE"
        )
        .is_none());
    }
}
