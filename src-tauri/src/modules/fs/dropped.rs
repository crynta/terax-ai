//! A picture dropped right after it was taken lies in a folder that only the
//! app that got the drop may read, and only for a moment. A program in the
//! terminal gets a private copy of it instead. Other files stay where they are.
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};
use tauri::Manager;

#[cfg(unix)]
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PATHS: usize = 256;
/// A conversation can come back to its picture for this long.
const KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const FOLDER: &str = "dropped";

fn folder(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    Ok(cache.join(FOLDER))
}

/// The paths to hand to a terminal, in the same order.
#[tauri::command]
#[specta::specta]
pub async fn terminal_drop_paths(
    app: tauri::AppHandle,
    paths: Vec<String>,
) -> Result<Vec<String>, String> {
    let folder = folder(&app)?;
    super::blocking(move || Ok(settle(paths, &std::env::temp_dir(), &folder))).await
}

pub(crate) fn sweep(app: &tauri::AppHandle) {
    if let Ok(folder) = folder(app) {
        tauri::async_runtime::spawn_blocking(move || remove_old(&folder, SystemTime::now()));
    }
}

fn settle(paths: Vec<String>, temp: &Path, folder: &Path) -> Vec<String> {
    let mut left = MAX_PATHS;
    paths
        .into_iter()
        .map(|path| {
            if left == 0 || !passing(Path::new(&path), temp) {
                return path;
            }
            left -= 1;
            match keep(Path::new(&path), folder) {
                Ok(copy) => super::to_canon(copy),
                Err(error) => {
                    // The kind only: the name can say what is in the picture.
                    log::warn!("could not keep a dropped file: {:?}", error.kind());
                    path
                }
            }
        })
        .collect()
}

/// In the folder where macOS hands files from one app to another.
fn passing(path: &Path, temp: &Path) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let real = |path: &Path| match path.strip_prefix("/private") {
        Ok(rest) => Path::new("/").join(rest),
        Err(_) => path.to_owned(),
    };
    real(path)
        .strip_prefix(real(temp))
        .is_ok_and(|rest| match rest.components().next() {
            Some(Component::Normal(first)) => {
                first == "TemporaryItems"
                    && rest.components().count() > 1
                    && rest.components().all(|c| matches!(c, Component::Normal(_)))
            }
            _ => false,
        })
}

#[cfg(unix)]
fn keep(source: &Path, folder: &Path) -> io::Result<PathBuf> {
    use std::io::Read;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let size = file.metadata().map(|m| m.is_file().then_some(m.len()))?;
    if size.ok_or(io::ErrorKind::InvalidInput)? > MAX_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    // A folder of its own lets the copy keep the name people know.
    let own = tempfile::Builder::new()
        .prefix("")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(folder)?;
    let target = own.path().join(name);
    let mut copy = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&target)?;
    if io::copy(&mut file.take(MAX_BYTES + 1), &mut copy)? > MAX_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let _ = own.keep();
    Ok(target)
}

#[cfg(not(unix))]
fn keep(_: &Path, _: &Path) -> io::Result<PathBuf> {
    Err(io::ErrorKind::Unsupported.into())
}

fn remove_old(folder: &Path, now: SystemTime) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let old = entry.metadata().is_ok_and(|m| {
            m.is_dir()
                && m.modified()
                    .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEPT))
        });
        if old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const NAME: &str = "Screenshot 2026-12-24 at 12.36.05\u{202f}AM.png";

    #[test]
    fn a_fresh_screenshot_is_copied_and_other_files_stay_where_they_are() {
        let home = tempfile::tempdir().unwrap();
        let (temp, folder) = (home.path().join("T"), home.path().join("cache/dropped"));
        let shot = temp
            .join("TemporaryItems/NSIRD_screencaptureui_x/")
            .join(NAME);
        fs::create_dir_all(shot.parent().unwrap()).unwrap();
        fs::write(&shot, "picture").unwrap();
        let near = temp.join("note.png");
        fs::write(&near, "note").unwrap();
        let gone = shot.with_file_name("gone.png");
        let text = |p: &Path| p.to_str().unwrap().to_owned();
        let given = vec![text(&near), text(&shot), text(&shot), text(&gone)];
        let paths = settle(given, &temp, &folder);
        assert_eq!((&paths[0], &paths[3]), (&text(&near), &text(&gone)));
        assert_ne!(paths[1], paths[2]);
        // macOS takes the original away as soon as the picture is saved.
        fs::remove_file(&shot).unwrap();
        for copy in &paths[1..3] {
            let copy = Path::new(copy);
            assert!(copy.starts_with(&folder) && copy.ends_with(NAME));
            assert_eq!(fs::read(copy).unwrap(), b"picture");
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(copy), 0o600);
            assert_eq!(mode(copy.parent().unwrap()), 0o700);
        }
        remove_old(&folder, SystemTime::now() + KEPT - Duration::from_secs(60));
        assert!(Path::new(&paths[1]).exists());
        remove_old(&folder, SystemTime::now() + KEPT + Duration::from_secs(60));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[test]
    fn links_folders_large_files_and_other_places_are_not_copied() {
        let home = tempfile::tempdir().unwrap();
        let (temp, folder) = (home.path().join("T"), home.path().join("dropped"));
        let items = temp.join("TemporaryItems");
        fs::create_dir_all(items.join("folder.png")).unwrap();
        let secret = home.path().join("secret");
        fs::write(&secret, "secret").unwrap();
        std::os::unix::fs::symlink(&secret, items.join("link.png")).unwrap();
        let large = fs::File::create(items.join("large.png")).unwrap();
        large.set_len(MAX_BYTES + 1).unwrap();
        for name in ["folder.png", "link.png", "large.png"] {
            assert!(passing(&items.join(name), &temp));
            assert!(keep(&items.join(name), &folder).is_err(), "{name}");
        }
        for other in [
            secret,
            items.clone(),
            items.join("../../secret"),
            temp.join("other/TemporaryItems/a.png"),
        ] {
            assert!(!passing(&other, &temp), "{}", other.display());
        }
        let real = Path::new("/private/var/folders/a/b/T/TemporaryItems/x/a.png");
        assert!(passing(real, Path::new("/var/folders/a/b/T/")));
        assert!(!folder.exists() || fs::read_dir(&folder).unwrap().count() == 0);
    }
}
