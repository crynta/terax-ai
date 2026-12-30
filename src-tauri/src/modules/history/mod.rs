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
    read_histories_from(
        dirs::home_dir().as_deref(),
        std::env::var_os("HISTFILE").map(PathBuf::from),
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
    )
}

fn read_histories_from(
    home: Option<&Path>,
    histfile: Option<PathBuf>,
    data_home: Option<PathBuf>,
) -> Vec<(String, i64)> {
    use std::io::Read;

    let mut all = Vec::new();
    if let Some(mut file) = history_file(home, ".zsh_history", histfile) {
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_ok() {
            let content = String::from_utf8_lossy(&demetafy(&bytes)).into_owned();
            all.extend(parse_zsh(&content));
        }
    }
    if let Some(file) = history_file(home, ".bash_history", None) {
        if let Ok(content) = std::io::read_to_string(file) {
            all.extend(parse_bash(&content));
        }
    }
    if let Some(file) = history_file(
        home,
        ".local/share/fish/fish_history",
        fish_override(data_home),
    ) {
        if let Ok(content) = std::io::read_to_string(file) {
            all.extend(parse_fish(&content));
        }
    }
    all
}

fn history_file(
    home: Option<&Path>,
    default: &str,
    configured: Option<PathBuf>,
) -> Option<std::fs::File> {
    use std::io::ErrorKind;

    let fallback = || home.map(|h| h.join(default)).filter(|path| path.is_file());
    let path = match configured {
        Some(path) if path.as_os_str().is_empty() || path == Path::new("/dev/null") => return None,
        #[cfg(windows)]
        Some(path)
            if path
                .as_os_str()
                .eq_ignore_ascii_case(std::ffi::OsStr::new("NUL")) =>
        {
            return None
        }
        Some(path) => match path.metadata() {
            Ok(meta) if meta.is_file() => path,
            Ok(meta) if meta.is_dir() => fallback()?,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                fallback()?
            }
            _ => return None,
        },
        None => fallback()?,
    };

    // The path can change between the metadata check and open. Never wait for
    // a pipe writer, and only read the regular file we actually opened.
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

fn fish_override(data_home: Option<PathBuf>) -> Option<PathBuf> {
    data_home
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("fish/fish_history"))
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
    fn fish_requires_an_absolute_data_directory() {
        assert_eq!(fish_override(Some(PathBuf::new())), None);
        assert_eq!(fish_override(Some("relative".into())), None);
    }

    #[test]
    fn missing_history_and_directories_fall_back_to_regular_home_files() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        std::fs::write(home.join(".zsh_history"), "echo previous\n").unwrap();
        let fish = home.join(".local/share/fish/fish_history");
        std::fs::create_dir_all(fish.parent().unwrap()).unwrap();
        std::fs::write(fish, "- cmd: echo other\n").unwrap();
        let expected = read_histories_from(Some(home), None, None);
        assert_eq!(expected.len(), 2);

        let data = home.join("data");
        let custom = data.join("fish/fish_history");
        let read = || read_histories_from(Some(home), Some(custom.clone()), Some(data.clone()));
        assert_eq!(read(), expected);
        std::fs::create_dir_all(&custom).unwrap();
        assert_eq!(read(), expected);
    }

    #[test]
    fn custom_files_win_over_the_defaults() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let zsh = home.join("custom zsh");
        let data = home.join("data");
        std::fs::write(home.join(".zsh_history"), "echo old\n").unwrap();
        std::fs::write(&zsh, "echo current\n").unwrap();
        std::fs::create_dir_all(data.join("fish")).unwrap();
        std::fs::write(data.join("fish/fish_history"), "- cmd: echo fish\n").unwrap();
        let history = read_histories_from(Some(home), Some(zsh), Some(data));
        let commands: Vec<_> = history
            .iter()
            .map(|(command, _)| command.as_str())
            .collect();
        assert_eq!(commands, ["echo current", "echo fish"]);
    }

    #[test]
    fn disabled_zsh_history_stays_empty_even_with_a_saved_file() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        std::fs::write(home.join(".zsh_history"), "echo previous\n").unwrap();
        assert!(read_histories_from(Some(home), Some(PathBuf::new()), None).is_empty());
        let disabled = if cfg!(windows) { "NUL" } else { "/dev/null" };
        assert!(read_histories_from(Some(home), Some(disabled.into()), None).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn history_skips_devices_and_follows_links_to_files() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        symlink("/dev/null", home.join(".bash_history")).unwrap();
        assert!(history_file(Some(home), ".bash_history", None).is_none());
        let target = home.join("custom history");
        std::fs::write(&target, "echo current\n").unwrap();
        symlink(target, home.join(".zsh_history")).unwrap();
        let device = home.join(".bash_history");
        assert!(read_histories_from(Some(home), Some(device), None).is_empty());
        assert_eq!(
            read_histories_from(Some(home), None, None),
            vec![("echo current".to_string(), 0)]
        );
    }
}
