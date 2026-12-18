use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use serde::Serialize;
use tauri::{Manager, WebviewWindow};
use tokio::sync::{watch, Semaphore};

use super::{
    bounded, checkout, common_dir, paths, worktree, GitError, Result, WorkspaceEnv,
    WorkspaceRegistry,
};

#[derive(Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorktreeSize {
    Measured { bytes: u64, files: u64 },
    Cancelled,
}

type ScanId = (String, String);
static SCANS: LazyLock<Mutex<HashMap<ScanId, watch::Sender<bool>>>> = LazyLock::new(Mutex::default);
static DISK_SLOTS: Semaphore = Semaphore::const_new(2);

struct Scan(ScanId);

impl Scan {
    fn start(id: ScanId) -> Result<(Self, watch::Receiver<bool>)> {
        let mut scans = SCANS.lock().unwrap_or_else(|e| e.into_inner());
        if id.1.is_empty() || id.1.len() > 128 || scans.len() >= 64 || scans.contains_key(&id) {
            return Err(GitError::command(
                "worktree size",
                "use a new request ID or cancel a pending request",
            ));
        }
        let (send, receive) = watch::channel(false);
        scans.insert(id.clone(), send);
        Ok((Self(id), receive))
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        if let Some(send) = SCANS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0)
        {
            send.send_replace(true);
        }
    }
}

fn measure(path: &Path, cancel: &watch::Receiver<bool>) -> Result<WorktreeSize> {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut pending = vec![path.to_owned()];
    while let Some(dir) = pending.pop() {
        if *cancel.borrow() {
            return Ok(WorktreeSize::Cancelled);
        }
        if !paths::directory(&dir)? {
            return Err(GitError::NotADirectory(dir.display().to_string()));
        }
        for item in fs::read_dir(dir)? {
            if *cancel.borrow() {
                return Ok(WorktreeSize::Cancelled);
            }
            // NTFS can cache an old length here after a write through another hard link.
            let path = item?.path();
            let meta = fs::symlink_metadata(&path)?;
            if paths::is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                files += 1;
                bytes = bytes
                    .checked_add(meta.len())
                    .ok_or_else(|| GitError::command("worktree size", "folder is too large"))?;
            }
        }
    }
    Ok(WorktreeSize::Measured { bytes, files })
}

// Stop waiting even if the worker is in an OS call to an unresponsive drive.
// It retains its permit and stops at the next directory entry.
async fn scan(
    id: ScanId,
    resolve: impl FnOnce() -> Result<std::path::PathBuf> + Send + 'static,
) -> Result<WorktreeSize> {
    let (_scan, mut stop) = Scan::start(id)?;
    let cancel = stop.clone();
    tokio::select! {
        biased;
        _ = stop.changed() => Ok(WorktreeSize::Cancelled),
        result = async move {
            let permit = DISK_SLOTS.acquire().await.expect("static semaphore");
            let path = bounded(resolve).await?;
            tauri::async_runtime::spawn_blocking(move || {
                let _permit = permit;
                measure(&path, &cancel)
            }).await.map_err(|e| GitError::command("worktree size", e.to_string()))?
        } => result,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn git_worktree_size(
    repo_root: String,
    path: String,
    request_id: String,
    workspace: Option<WorkspaceEnv>,
    window: WebviewWindow,
) -> std::result::Result<WorktreeSize, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    if workspace.is_wsl() {
        return Err("Worktree size is not supported in WSL.".into());
    }
    scan((window.label().to_owned(), request_id), move || {
        let registry = window.state::<WorkspaceRegistry>();
        let (repo, entries) = worktree::listed_repository(&registry, &repo_root, &workspace)?;
        let entry = entries
            .into_iter()
            .find(|e| paths::same(Path::new(&e.path), Path::new(&path)))
            .ok_or(GitError::InvalidPath(path))?;
        let common = common_dir(&repo)?;
        let (target, _) = checkout(&registry, &repo, &common, &entry)?;
        Ok(target.local_path)
    })
    .await
    .map_err(Into::into)
}

#[tauri::command]
#[specta::specta]
pub fn git_worktree_size_cancel(window: WebviewWindow, request_id: String) -> bool {
    cancel(&(window.label().to_owned(), request_id))
}

fn cancel(id: &ScanId) -> bool {
    let scans = SCANS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(send) = scans.get(id) {
        send.send_replace(true);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::git::testutil::scratch;

    #[tokio::test]
    async fn cancellation_releases_the_caller_while_a_drive_is_still_blocked() {
        let (_keep, root) = scratch();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (unblock, wait) = std::sync::mpsc::channel();
        let id = ("main".into(), String::from("slow-drive"));
        let job = tokio::spawn(scan(id.clone(), move || {
            entered.send(()).unwrap();
            wait.recv().unwrap();
            Ok(root)
        }));
        ready.await.unwrap();
        assert!(Scan::start(id.clone()).is_err());
        assert!(!cancel(&("other".into(), id.1.clone())));
        assert!(cancel(&id));
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), job).await;
        unblock.send(()).unwrap();
        assert_eq!(result.unwrap().unwrap().unwrap(), WorktreeSize::Cancelled);
        assert!(!cancel(&id));
    }

    #[test]
    fn measures_the_current_length_after_an_edit_through_another_hard_link() {
        let (_keep, base) = scratch();
        let root = base.join("checkout");
        fs::create_dir(&root).unwrap();
        let file = root.join("file");
        let alias = base.join("other name");
        fs::write(&file, "four").unwrap();
        fs::hard_link(&file, &alias).unwrap();
        fs::write(alias, "changed data").unwrap();

        assert_eq!(
            measure(&root, &watch::channel(false).1).unwrap(),
            WorktreeSize::Measured {
                bytes: 12,
                files: 1
            }
        );
    }

    #[tokio::test]
    async fn includes_ignored_data_and_never_follows_a_link() {
        let (_keep, base) = scratch();
        let root = base.join("checkout");
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/binary"), [1; 255]).unwrap();
        fs::write(root.join("text"), "hello").unwrap();
        let outside = base.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file"), "do not count").unwrap();
        let link = root.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            for path in [&link, &outside] {
                assert!(!path.to_str().unwrap().contains(['%', '"', '\r', '\n']));
            }
            let result = std::process::Command::new("cmd.exe")
                .args(["/D", "/V:OFF", "/C"])
                .raw_arg(format!(
                    "mklink /J \"{}\" \"{}\"",
                    link.display(),
                    outside.display()
                ))
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        assert!(paths::is_link(&fs::symlink_metadata(&link).unwrap()));
        assert!(link.join("file").is_file());
        assert_eq!(
            scan(("main".into(), "size".into()), move || Ok(root))
                .await
                .unwrap(),
            WorktreeSize::Measured {
                bytes: 260,
                files: 2
            }
        );
        #[cfg(windows)]
        fs::remove_dir(link).unwrap();
        assert!(outside.join("file").is_file());
    }
}
