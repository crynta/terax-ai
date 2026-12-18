mod index;
mod parse;

use index::HistoryIndex;
use parse::{demetafy, parse_bash, parse_fish, parse_zsh};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct Inner {
    index: Mutex<Option<HistoryIndex>>,
    /// Flips once the (slow) first build has finished; later calls are cheap
    /// enough to answer without leaving the async worker.
    ready: AtomicBool,
    /// PATH executables, scanned only when command-name completion asks.
    path_cmds: OnceLock<Vec<String>>,
}

#[derive(Default, Clone)]
pub struct HistoryState(Arc<Inner>);

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn read_histories() -> Vec<(String, i64)> {
    let mut all = Vec::new();
    let home = dirs::home_dir();

    let histfile = std::env::var_os("HISTFILE").map(PathBuf::from);
    if let Some(path) = zsh_histfile(home.as_deref(), histfile) {
        if let Ok(bytes) = std::fs::read(&path) {
            let content = String::from_utf8_lossy(&demetafy(&bytes)).into_owned();
            all.extend(parse_zsh(&content));
        }
    }
    if let Some(path) = history_file(home.as_deref(), ".bash_history", None) {
        if let Ok(content) = std::fs::read_to_string(path) {
            all.extend(parse_bash(&content));
        }
    }
    let data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    if let Some(path) = fish_histfile(home.as_deref(), data_home) {
        if let Ok(content) = std::fs::read_to_string(&path) {
            all.extend(parse_fish(&content));
        }
    }
    all
}

fn history_file(
    home: Option<&Path>,
    default: &str,
    configured: Option<PathBuf>,
) -> Option<PathBuf> {
    use std::io::ErrorKind;

    if let Some(path) = configured {
        // A missing file or directory collision can use the default. A device
        // such as /dev/null, a pipe or an inaccessible override must not cause
        // completion to read an unrelated history.
        match path.metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta) => return meta.is_file().then_some(path),
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(_) => return None,
        }
    }
    let file = home?.join(default);
    file.is_file().then_some(file)
}

fn zsh_histfile(home: Option<&Path>, histfile: Option<PathBuf>) -> Option<PathBuf> {
    // A Unix shell can pass this spelling to the Windows process unchanged.
    if histfile.as_deref() == Some(Path::new("/dev/null")) {
        return None;
    }
    history_file(home, ".zsh_history", histfile)
}

fn fish_histfile(home: Option<&Path>, data_home: Option<PathBuf>) -> Option<PathBuf> {
    // Relative XDG paths would search the launch directory.
    let configured = data_home
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("fish/fish_history"));
    history_file(home, ".local/share/fish/fish_history", configured)
}

fn scan_path() -> Vec<String> {
    use std::collections::HashSet;
    let mut set: HashSet<String> = HashSet::new();
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                if is_executable(&entry) {
                    if let Some(name) = entry.file_name().to_str() {
                        set.insert(name.to_string());
                    }
                }
            }
        }
    }
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort();
    v
}

#[cfg(unix)]
fn is_executable(entry: &std::fs::DirEntry) -> bool {
    use std::os::unix::fs::PermissionsExt;
    entry
        .metadata()
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(windows)]
fn is_executable(entry: &std::fs::DirEntry) -> bool {
    match entry.file_name().to_str() {
        Some(name) => {
            let lower = name.to_ascii_lowercase();
            [".exe", ".cmd", ".bat", ".com", ".ps1"]
                .iter()
                .any(|e| lower.ends_with(e))
        }
        None => false,
    }
}

impl HistoryState {
    pub(crate) fn list(&self, query: &str, limit: usize) -> Vec<String> {
        self.with_index(|i| i.list(query, limit))
    }

    fn with_index<T>(&self, f: impl FnOnce(&mut HistoryIndex) -> T) -> T {
        let mut guard = self.0.index.lock().unwrap_or_else(|e| e.into_inner());
        let index = guard.get_or_insert_with(|| HistoryIndex::build(read_histories()));
        self.0.ready.store(true, Ordering::Release);
        f(index)
    }

    fn path_commands(&self) -> &[String] {
        self.0.path_cmds.get_or_init(scan_path)
    }

    /// Whether a query can be answered without a slow first-time build.
    fn is_warm(&self, needs_path: bool) -> bool {
        self.0.ready.load(Ordering::Acquire) && (!needs_path || self.0.path_cmds.get().is_some())
    }
}

/// The first call parses every history file; once warm, queries are
/// microseconds and run inline instead of paying for a pool hop per keystroke.
async fn run<T, F>(state: &HistoryState, needs_path: bool, work: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(&HistoryState) -> T + Send + 'static,
{
    if state.is_warm(needs_path) {
        return Some(work(state));
    }
    let state = state.clone();
    tauri::async_runtime::spawn_blocking(move || work(&state))
        .await
        .ok()
}

#[tauri::command]
#[specta::specta]
pub async fn history_suggest(
    state: tauri::State<'_, HistoryState>,
    line: String,
) -> Result<Option<String>, String> {
    Ok(run(state.inner(), false, move |s| {
        s.with_index(|i| i.suggest(&line))
    })
    .await
    .flatten())
}

#[tauri::command]
#[specta::specta]
pub async fn history_commands(
    state: tauri::State<'_, HistoryState>,
    prefix: String,
    limit: Option<usize>,
) -> Result<Vec<String>, String> {
    Ok(run(state.inner(), true, move |s| {
        // Warm the index first so the PATH scan is the only cold cost left.
        s.with_index(|_| ());
        let path = s.path_commands();
        s.with_index(|i| i.complete_commands(path, &prefix, limit.unwrap_or(50)))
    })
    .await
    .unwrap_or_default())
}

#[tauri::command]
#[specta::specta]
pub async fn history_list(
    state: tauri::State<'_, HistoryState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<String>, String> {
    Ok(run(state.inner(), false, move |s| {
        s.list(&query, limit.unwrap_or(200))
    })
    .await
    .unwrap_or_default())
}

// Called on every accepted command so in-memory history stays hot without a
// re-read. Only ever fed prompt-mode commands, never raw running-mode input,
// so passwords typed into a running command never enter history.
#[tauri::command]
#[specta::specta]
pub async fn history_record(
    state: tauri::State<'_, HistoryState>,
    command: String,
) -> Result<(), String> {
    run(state.inner(), false, move |s| {
        s.with_index(|i| i.record(&command, now()))
    })
    .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cold_builds_leave_the_async_worker() {
        let state = HistoryState::default();
        assert!(!state.is_warm(false), "nothing parsed yet");
        state.0.ready.store(true, Ordering::Release);
        assert!(state.is_warm(false));
        assert!(
            !state.is_warm(true),
            "command-name completion also needs the PATH scan"
        );
        state.0.path_cmds.set(Vec::new()).unwrap();
        assert!(state.is_warm(true));
    }

    #[test]
    fn zsh_uses_an_existing_histfile_or_falls_back_to_home() {
        let home = tempfile::tempdir().unwrap();
        let custom = home.path().join("custom history");
        std::fs::write(&custom, b"").unwrap();
        assert_eq!(zsh_histfile(None, Some(custom.clone())), Some(custom));
        let default = home.path().join(".zsh_history");
        std::fs::write(&default, b"").unwrap();
        for configured in [
            None,
            Some(home.path().join("missing")),
            Some(home.path().to_owned()),
        ] {
            assert_eq!(
                zsh_histfile(Some(home.path()), configured).as_ref(),
                Some(&default)
            );
        }
        assert_eq!(zsh_histfile(None, None), None);
    }

    #[test]
    fn fish_only_uses_an_existing_history_under_an_absolute_data_home() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir_in(".").unwrap();
        let absolute = data.path().canonicalize().unwrap();
        let history = absolute.join("fish/fish_history");
        std::fs::create_dir(absolute.join("fish")).unwrap();
        std::fs::write(&history, b"").unwrap();
        let relative = PathBuf::from(data.path().file_name().unwrap());
        assert!(relative.join("fish/fish_history").is_file());

        assert_eq!(fish_histfile(None, Some(absolute)), Some(history));
        let default = home.path().join(".local/share/fish/fish_history");
        std::fs::create_dir_all(default.parent().unwrap()).unwrap();
        std::fs::write(&default, b"").unwrap();
        let invalid = home.path().join("invalid");
        std::fs::create_dir_all(invalid.join("fish/fish_history")).unwrap();
        for data_home in [
            None,
            Some(PathBuf::new()),
            Some(relative),
            Some(invalid),
            Some(home.path().join("missing")),
        ] {
            assert_eq!(
                fish_histfile(Some(home.path()), data_home).as_ref(),
                Some(&default)
            );
        }
        assert_eq!(fish_histfile(None, None), None);
    }

    #[test]
    fn history_defaults_must_be_regular_files() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        assert_eq!(zsh_histfile(Some(home), None), None);
        assert_eq!(fish_histfile(Some(home), None), None);
        let bash = home.join(".bash_history");
        std::fs::write(&bash, b"").unwrap();
        assert_eq!(history_file(Some(home), ".bash_history", None), Some(bash));
        std::fs::create_dir(home.join(".zsh_history")).unwrap();
        std::fs::create_dir_all(home.join(".local/share/fish/fish_history")).unwrap();
        assert_eq!(zsh_histfile(Some(home), None), None);
        assert_eq!(fish_histfile(Some(home), None), None);
    }

    #[test]
    fn a_null_device_does_not_redirect_completion_to_an_old_history() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(".zsh_history"), b"old command").unwrap();
        assert_eq!(
            zsh_histfile(Some(home.path()), Some("/dev/null".into())),
            None
        );
        #[cfg(windows)]
        assert_eq!(zsh_histfile(Some(home.path()), Some("NUL".into())), None);
    }

    #[cfg(unix)]
    #[test]
    fn fish_skips_a_device_even_when_home_contains_a_history() {
        let home = tempfile::tempdir().unwrap();
        let default = home.path().join(".local/share/fish/fish_history");
        std::fs::create_dir_all(default.parent().unwrap()).unwrap();
        std::fs::write(default, b"old command").unwrap();
        let data = home.path().join("custom");
        std::fs::create_dir_all(data.join("fish")).unwrap();
        std::os::unix::fs::symlink("/dev/null", data.join("fish/fish_history")).unwrap();
        assert_eq!(fish_histfile(Some(home.path()), Some(data)), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_completion_recognizes_launcher_extensions_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "app.exe",
            "RUN.CMD",
            "tool.bat",
            "legacy.com",
            "script.ps1",
            "readme.txt",
            "noext",
        ] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(Result::unwrap)
            .filter(is_executable)
            .map(|entry| entry.file_name().to_string_lossy().to_ascii_lowercase())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["app.exe", "legacy.com", "run.cmd", "script.ps1", "tool.bat"]
        );
    }
}
