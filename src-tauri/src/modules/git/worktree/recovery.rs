//! Keep the checkout recoverable while Git drops its registration. An editor
//! may save through an already open handle even after the last status check.

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use same_file::Handle;

use super::removal::{RemovalOutcome, RemovalRemainder};
use super::{
    list_entries, paths, GitError, ResolvedGitDirectory, Result, WorktreeEntry,
    WorktreeRemoveReport,
};

const MAX_ADMIN_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ADMIN_ENTRIES: usize = 4096;
// Includes tracked files, unlike the smaller ignored-entry budget.
const MAX_CHECKOUT_ENTRIES: usize = 250_000;

pub(super) struct Backup {
    checkout: Handle,
    tree: u64,
    dir: PathBuf,
    gitfile: Vec<u8>,
    files: Vec<(PathBuf, Vec<u8>)>,
}

#[derive(Debug)]
pub(super) struct SavedCheckout {
    pub path: PathBuf,
    checkout: Handle,
    container: Handle,
}

impl SavedCheckout {
    // Trash restores an item to its original parent. Keep the private folder
    // with the checkout so that parent still exists when the user restores it.
    fn recycle_target(&self) -> Result<Option<PathBuf>> {
        let Some(container) = self.path.parent() else {
            return Ok(None);
        };
        // Windows may permanently delete items on a share or removable drive.
        // Leave the recovery folder in place on those volumes.
        #[cfg(windows)]
        if !on_fixed_drive(container) {
            return Ok(None);
        }
        if !paths::directory(&self.path)?
            || Handle::from_path(container)? != self.container
            || Handle::from_path(&self.path)? != self.checkout
        {
            return Ok(None);
        }
        let mut contents = fs::read_dir(container)?;
        let only = contents.next().transpose()?;
        if only.is_some_and(|entry| entry.path() == self.path) && contents.next().is_none() {
            Ok(Some(container.to_owned()))
        } else {
            Ok(None)
        }
    }
}

#[cfg(windows)]
fn on_fixed_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;

    if !path.is_absolute() {
        return false;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return false;
    };
    // A mapped network share also has a drive letter.
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: root is a NUL-terminated drive root, valid for the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
}

#[test]
#[cfg(windows)]
fn network_recovery_paths_never_go_to_the_recycle_bin() {
    for path in [
        r"\\server\share\tree",
        r"\\?\UNC\server\share\tree",
        r"\\wsl.localhost\Ubuntu\home\tree",
    ] {
        assert!(!on_fixed_drive(Path::new(path)));
    }
}

impl Backup {
    pub fn prepare(root: &Path, dir: &Path) -> Result<Self> {
        let checkout = Handle::from_path(root)?;
        let tree = check_tree(root, &mut EntryBudget(MAX_CHECKOUT_ENTRIES), check_sharing)?;
        let gitfile = paths::read_gitfile(&root.join(".git"))?;
        let mut files = Vec::new();
        let mut remaining = MAX_ADMIN_BYTES;
        let mut pending = vec![dir.to_owned()];
        let mut entries = 0;
        while let Some(folder) = pending.pop() {
            if !paths::directory(&folder)? {
                return Err(GitError::NotADirectory(folder.display().to_string()));
            }
            for item in fs::read_dir(folder)? {
                let item = item?;
                let meta = item.metadata()?;
                entries += 1;
                if paths::is_link(&meta) || entries > MAX_ADMIN_ENTRIES {
                    return Err(GitError::Unsupported(
                        "unexpected worktree metadata. Check the Git directory.",
                    ));
                }
                let path = item.path();
                if meta.is_dir() {
                    if item.file_name() == "modules" {
                        return Err(GitError::Unsupported(
                            "the worktree contains private submodule data",
                        ));
                    }
                    pending.push(path);
                } else {
                    if !meta.is_file()
                        || meta.len() > remaining
                        || path.extension().is_some_and(|ext| ext == "lock")
                    {
                        return Err(GitError::command(
                            "cannot back up Git metadata",
                            path.display().to_string(),
                        ));
                    }
                    let mut data = Vec::new();
                    File::open(&path)?
                        .take(meta.len() + 1)
                        .read_to_end(&mut data)?;
                    if data.len() as u64 != meta.len() {
                        return Err(GitError::command(
                            "Git metadata changed",
                            path.display().to_string(),
                        ));
                    }
                    remaining -= meta.len();
                    files.push((path, data));
                }
            }
        }
        Ok(Self {
            checkout,
            tree,
            dir: dir.to_owned(),
            gitfile,
            files,
        })
    }

    pub fn verify(&self, root: &Path, common: &Path) -> Result<()> {
        if paths::linked_dir(root, common)? != self.dir {
            return Err(GitError::command("worktree", "the Git directory changed"));
        }
        self.verify_metadata(root)
    }

    fn verify_metadata(&self, root: &Path) -> Result<()> {
        if Handle::from_path(root)? != self.checkout
            || verify_or_missing(&root.join(".git"), &self.gitfile)?
        {
            return Err(GitError::command(
                "worktree",
                "the checkout was replaced. Refresh the list.",
            ));
        }
        for (path, data) in &self.files {
            if !paths::directory(path.parent().expect("private Git directory"))?
                || verify_or_missing(path, data)?
            {
                return Err(GitError::command(
                    "worktree",
                    "Git metadata changed. Refresh the list.",
                ));
            }
        }
        Ok(())
    }

    pub fn hold(&self, root: &Path) -> Result<SavedCheckout> {
        let parent = root
            .parent()
            .ok_or_else(|| GitError::InvalidPath(root.display().to_string()))?;
        let name = root
            .file_name()
            .ok_or_else(|| GitError::InvalidPath(root.display().to_string()))?;
        let checkout = Handle::from_path(root)?;
        if checkout != self.checkout {
            return Err(GitError::command("worktree", "the checkout was replaced"));
        }
        let prefix = format!("Terax recovery - {:.32} - ", name.to_string_lossy());
        let mut builder = tempfile::Builder::new();
        builder.prefix(&prefix);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let folder = builder.tempdir_in(parent)?;
        let identity = Handle::from_path(folder.path())?;
        // Disarm TempDir before it contains any user data.
        let container = folder.keep();
        let saved = container.join(name);
        if let Err(e) = fs::rename(root, &saved) {
            let _ = fs::remove_dir(container);
            return Err(e.into());
        }
        Ok(SavedCheckout {
            path: saved,
            checkout,
            container: identity,
        })
    }

    pub fn unchanged(&self, saved: &Path) -> Result<bool> {
        if !paths::directory(saved)? {
            return Ok(false);
        }
        self.verify_metadata(saved)?;
        Ok(check_tree(saved, &mut EntryBudget(MAX_CHECKOUT_ENTRIES), |_| Ok(()))? == self.tree)
    }

    pub fn put_back(&self, saved: &Path, root: &Path, common: &Path) -> Result<()> {
        require_absent(root)?;
        if !paths::directory(saved)? || Handle::from_path(saved)? != self.checkout {
            return Err(GitError::command("worktree", "recovery folder changed"));
        }
        fs::rename(saved, root)?;
        if let Some(empty) = saved.parent() {
            let _ = fs::remove_dir(empty);
        }
        self.restore(root, common)
    }

    pub fn restore(&self, root: &Path, common: &Path) -> Result<()> {
        if !paths::directory(root)? {
            return Ok(());
        }
        if Handle::from_path(root)? != self.checkout || !paths::directory(common)? {
            return Err(GitError::command(
                "worktree",
                "the original checkout is no longer at this path",
            ));
        }
        let gitfile = root.join(".git");
        verify_or_missing(&gitfile, &self.gitfile)?;
        // Restore only the files Git removed. Existing metadata must match,
        // including the backlink. A different checkout is never adopted.
        if paths::directory(&self.dir)? {
            for (file, bytes) in &self.files {
                if paths::directory(file.parent().expect("private Git directory"))? {
                    verify_or_missing(file, bytes)?;
                }
            }
        }
        for (file, bytes) in &self.files {
            let parent = file.parent().expect("private Git directory");
            if !paths::directory(parent)? {
                fs::create_dir_all(parent)?;
            }
            write_missing(file, bytes)?;
        }
        write_missing(&gitfile, &self.gitfile)?;
        self.verify(root, common)
    }
}

pub(super) fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(_) => Err(GitError::command(
            "worktree",
            "the original path is in use again",
        )),
    }
}

pub(super) fn record_saved(report: &mut WorktreeRemoveReport, saved: &Path) {
    if let Some(review) = &mut report.review {
        if !matches!(fs::symlink_metadata(saved), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            review.recovery_path = Some(crate::modules::git::utils::display_path(saved));
        }
    }
}

impl WorktreeRemoveReport {
    /// The desktop owns the Trash integration. A full or unavailable Trash
    /// leaves the original files at the returned recovery location.
    pub(in crate::modules::git) fn recycle_checkout(
        &mut self,
        recycle: impl FnOnce(&Path) -> bool,
    ) {
        let Some(review) = &mut self.review else {
            return;
        };
        if !self.removed
            || !matches!(
                review.outcome,
                RemovalOutcome::Removed | RemovalOutcome::BranchKept
            )
        {
            return;
        }
        let Some(saved) = &self.saved_checkout else {
            return;
        };
        let Ok(Some(folder)) = saved.recycle_target() else {
            return;
        };
        // Windows cannot move the parent while a child handle is open.
        // After this one attempt a failure leaves the path for manual recovery.
        self.saved_checkout = None;
        if recycle(&folder) && require_absent(&folder).is_ok() {
            review.recovery_path = None;
        }
    }
}

fn verify_or_missing(path: &Path, expected: &[u8]) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Ok(meta)
            if !paths::is_link(&meta)
                && meta.is_file()
                && meta.len() == expected.len() as u64
                && fs::read(path)? == expected =>
        {
            Ok(false)
        }
        _ => Err(GitError::command(
            "Git metadata changed. Inspect the worktree",
            path.display().to_string(),
        )),
    }
}

fn write_missing(path: &Path, bytes: &[u8]) -> Result<()> {
    if !verify_or_missing(path, bytes)? {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| GitError::InvalidPath(path.display().to_string()))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".terax-recovery-")
        .tempfile_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    publish(tmp, path)
}

fn publish(tmp: tempfile::NamedTempFile, path: &Path) -> Result<()> {
    if let Err(failure) = tmp.persist_noclobber(path) {
        let (_, saved) = failure.file.keep().map_err(|e| e.error)?;
        return Err(GitError::command(
            "could not restore Git metadata",
            format!(
                "{} ({}). Recovery copy: {}",
                path.display(),
                failure.error,
                saved.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn temporary_recovery_never_replaces_a_concurrent_write() {
    let tmp = tempfile::tempdir().unwrap();
    let index = tmp.path().join("index");
    let mut saved = tempfile::NamedTempFile::new_in(tmp.path()).unwrap();
    saved.write_all(b"complete index").unwrap();
    let copy = saved.path().to_owned();
    fs::write(&index, b"other index").unwrap();
    let err = publish(saved, &index).unwrap_err();
    assert!(err.to_string().contains(&copy.display().to_string()));
    assert_eq!(fs::read(&index).unwrap(), b"other index");
    assert_eq!(fs::read(copy).unwrap(), b"complete index");
}

pub(super) fn bare_repository(folder: &Path) -> Result<bool> {
    // A bare repository (even a freshly initialized one) has no .git child.
    for name in ["HEAD", "objects", "refs"] {
        match fs::symlink_metadata(folder.join(name)) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}

pub(super) struct EntryBudget(pub usize);

impl EntryBudget {
    pub fn take(&mut self) -> Result<()> {
        self.0 = self.0.checked_sub(1).ok_or(GitError::Unsupported(
            "too many worktree entries to verify. Clear generated files and try again.",
        ))?;
        Ok(())
    }
}

pub(super) fn check_tree(
    root: &Path,
    budget: &mut EntryBudget,
    check: impl Fn(&Path) -> Result<()>,
) -> Result<u64> {
    check(root)?;
    let mut stamp = DefaultHasher::new();
    let mut pending = vec![root.to_owned()];
    while let Some(folder) = pending.pop() {
        if !paths::directory(&folder)? {
            return Err(GitError::NotADirectory(folder.display().to_string()));
        }
        let mut items = Vec::new();
        for item in fs::read_dir(&folder)? {
            budget.take()?;
            items.push(item?);
        }
        items.sort_by_cached_key(|item| item.file_name());
        for item in items {
            let path = item.path();
            let meta = item.metadata()?;
            path.strip_prefix(root).expect("child").hash(&mut stamp);
            meta.file_type().hash(&mut stamp);
            meta.len().hash(&mut stamp);
            meta.modified()?.hash(&mut stamp);
            if (item.file_name().eq_ignore_ascii_case(".git") && folder != root)
                || (item.file_name().eq_ignore_ascii_case("HEAD") && bare_repository(&folder)?)
            {
                return Err(GitError::command(
                    "nested Git repository",
                    folder.display().to_string(),
                ));
            }
            if paths::is_link(&meta) {
                // Git unlinks genuine symlinks. Junctions and other reparse
                // points cannot be assumed to have the same behavior.
                if !meta.file_type().is_symlink() {
                    return Err(GitError::SymlinkRejected(path));
                }
                continue;
            }
            check(&path)?;
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(stamp.finish())
}

#[test]
fn tree_budget_bounds_a_wide_directory_before_sorting_or_opening_children() {
    let (_temp, root) = crate::modules::git::testutil::scratch();
    for name in ["a", "b", "c"] {
        fs::write(root.join(name), b"").unwrap();
    }
    let mut budget = EntryBudget(2);
    let error = check_tree(&root, &mut budget, |path| {
        assert_eq!(path, root);
        Ok(())
    })
    .unwrap_err();
    assert!(matches!(error, GitError::Unsupported(_)));
    assert_eq!(budget.0, 0);
    assert!(check_tree(&root, &mut EntryBudget(3), |_| Ok(())).is_ok());
}

#[cfg(not(windows))]
fn check_sharing(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(windows)]
fn check_sharing(path: &Path) -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    // Request DELETE access, never FILE_FLAG_DELETE_ON_CLOSE. A conflicting
    // handle then fails here, while the worktree is still intact.
    fs::OpenOptions::new()
        .access_mode(DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| {
            GitError::command(
                "close the file and retry",
                format!("{} ({e})", path.display()),
            )
        })?;
    Ok(())
}

pub(super) fn remainder(
    main: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    message: String,
) -> RemovalRemainder {
    let root = Path::new(&entry.path);
    let registered = list_entries(main)
        .ok()
        .map(|list| list.iter().any(|e| paths::same(Path::new(&e.path), root)));
    let folder_exists = paths::directory(root).ok();
    let mut remaining_paths = Vec::new();
    let mut truncated = false;
    if folder_exists == Some(true) {
        match fs::read_dir(root) {
            Ok(items) => {
                for item in items {
                    if remaining_paths.len() == 50 {
                        truncated = true;
                        break;
                    }
                    match item {
                        Ok(item) => {
                            remaining_paths.push(item.file_name().to_string_lossy().into_owned())
                        }
                        Err(_) => truncated = true,
                    }
                }
            }
            Err(_) => truncated = true,
        }
    }
    RemovalRemainder {
        message,
        registered,
        folder_exists,
        remaining_paths,
        truncated,
    }
}

pub(super) fn interrupted(
    main: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    report: &mut WorktreeRemoveReport,
    message: String,
) {
    if let Some(review) = &mut report.review {
        review.outcome = RemovalOutcome::Interrupted;
        let left = remainder(main, entry, message);
        report.removed = left.registered == Some(false) && left.folder_exists == Some(false);
        review.remainder = Some(left);
    }
}
