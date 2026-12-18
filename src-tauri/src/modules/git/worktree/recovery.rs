//! Keep the checkout recoverable while dropping its registration. An editor
//! may save through an already open handle even after the last status check.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};

use same_file::Handle;

use crate::modules::fs::mutate::rename_no_replace;

use super::removal::{RemovalOutcome, RemovalRemainder, WorktreeRemovalReview};
use super::{
    list_entries, paths, GitError, ResolvedGitDirectory, Result, WorktreeEntry,
    WorktreeRemoveReport,
};

mod objects;
mod registration;
pub(super) use objects::check_capacity;
use registration::Registration;
pub(super) use registration::{read_file, read_files};

// Includes tracked files, unlike the smaller ignored-entry budget.
const MAX_CHECKOUT_ENTRIES: usize = 250_000;

pub(super) struct Backup {
    checkout: Option<Checkout>,
    registration: Registration,
    saved: Option<SavedCheckout>,
}

struct Checkout {
    handle: Handle,
    tree: u64,
    gitfile: Vec<u8>,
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

fn private_dir(parent: &Path, prefix: &str) -> Result<tempfile::TempDir> {
    if !paths::directory(parent)? {
        return Err(GitError::NotADirectory(parent.display().to_string()));
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir_in(parent)?)
}

impl Backup {
    pub fn prepare(root: &Path, dir: &Path) -> Result<Self> {
        let checkout = if paths::directory(root)? {
            Some(Checkout {
                handle: Handle::from_path(root)?,
                tree: inspect_tree(root, &mut EntryBudget(MAX_CHECKOUT_ENTRIES), check_sharing)?,
                gitfile: paths::read_gitfile(&root.join(".git"))?,
            })
        } else {
            None
        };
        Ok(Self {
            checkout,
            registration: Registration::read(dir)?,
            saved: None,
        })
    }

    pub fn verify(&self, root: &Path, common: &Path) -> Result<()> {
        let dir = if let Some(checkout) = &self.checkout {
            checkout.verify(root)?;
            paths::linked_dir(root, common)?
        } else {
            paths::missing_dir(root, common)?
        };
        if !paths::same(&dir, &self.registration.dir) {
            return Err(GitError::command("worktree", "the Git directory changed"));
        }
        self.registration.verify()
    }

    pub fn persist(&mut self, common: &Path, review: &WorktreeRemovalReview) -> Result<bool> {
        self.registration.persist(common, review)
    }

    pub fn hold(&mut self, root: &Path) -> Result<PathBuf> {
        let parent = root
            .parent()
            .ok_or_else(|| GitError::InvalidPath(root.display().to_string()))?;
        let name = root
            .file_name()
            .ok_or_else(|| GitError::InvalidPath(root.display().to_string()))?;
        if !paths::directory(root)? {
            return Err(GitError::NotADirectory(root.display().to_string()));
        }
        let checkout = Handle::from_path(root)?;
        if !self.checkout.as_ref().is_some_and(|c| checkout == c.handle) {
            return Err(GitError::command("worktree", "the checkout was replaced"));
        }
        let prefix = format!("Terax recovery - {:.32} - ", name.to_string_lossy());
        let folder = private_dir(parent, &prefix)?;
        let identity = Handle::from_path(folder.path())?;
        // Disarm TempDir before it contains any user data.
        let container = folder.keep();
        let saved = container.join(name);
        if let Err(e) = rename_no_replace(root, &saved) {
            let _ = fs::remove_dir(container);
            return Err(e.into());
        }
        self.saved = Some(SavedCheckout {
            path: saved.clone(),
            checkout,
            container: identity,
        });
        Ok(saved)
    }

    pub fn unchanged(&self, saved: &Path) -> Result<bool> {
        let Some(checkout) = &self.checkout else {
            return Ok(false);
        };
        if !paths::directory(saved)? {
            return Ok(false);
        }
        checkout.verify(saved)?;
        Ok(check_tree(saved, &mut EntryBudget(MAX_CHECKOUT_ENTRIES))? == checkout.tree)
    }

    /// Unregister only the reviewed checkout. A changed registration goes
    /// back in place before the caller obtains a fresh preview.
    pub fn unregister(
        mut self,
        root: &Path,
        common: &Path,
        report: &mut WorktreeRemoveReport,
    ) -> Result<bool> {
        let review = report.review.as_ref().expect("confirmed removal");
        let result = (|| {
            // Keep the checkout in place until the index is safe. Otherwise
            // a concurrent worktree prune can remove a missing checkout's index.
            if !self.persist(common, review)? {
                return Ok(false);
            }
            if self.checkout.is_some() {
                let saved = self.hold(root)?;
                // Editors can still save through a handle opened before the move.
                if !self.unchanged(&saved)? {
                    return Ok(false);
                }
            }
            require_absent(root)?;
            Ok(true)
        })();
        let cleanup = self.finish(matches!(result, Ok(true)), root, common, report);
        with_recovery(result, cleanup)
    }

    fn put_back(&mut self, root: &Path, common: &Path) -> Result<()> {
        if let Some(saved) = &self.saved {
            require_absent(root)?;
            if !paths::directory(&saved.path)? || Handle::from_path(&saved.path)? != saved.checkout
            {
                return Err(GitError::command("worktree", "recovery folder changed"));
            }
            rename_no_replace(&saved.path, root)?;
            if let Some(empty) = saved.path.parent() {
                let _ = fs::remove_dir(empty);
            }
        }
        if !paths::directory(common)? {
            return Err(GitError::NotADirectory(common.display().to_string()));
        }
        if let Some(checkout) = &self.checkout {
            if !paths::directory(root)? {
                return Err(GitError::NotADirectory(root.display().to_string()));
            }
            checkout.verify(root)?;
        } else {
            require_absent(root)?;
        }
        self.registration.restore()
    }

    // On failure try to restore both halves. Report them independently:
    // the checkout may be back in place while the index still needs recovery.
    pub fn finish(
        mut self,
        removed: bool,
        root: &Path,
        common: &Path,
        report: &mut WorktreeRemoveReport,
    ) -> Result<()> {
        let result = if removed {
            Ok(())
        } else {
            self.put_back(root, common)
        };
        if let Some(saved) = self.saved {
            record_saved(report, &saved.path);
            if removed {
                report.saved_checkout = Some(saved);
            }
        }
        let review = report.review.as_mut().expect("confirmed removal");
        let cleanup = self.registration.finish(result.is_ok(), review);
        with_recovery(result, cleanup)
    }
}

fn with_recovery<T>(result: Result<T>, cleanup: Result<()>) -> Result<T> {
    match (result, cleanup) {
        (Err(error), Err(rollback)) => Err(GitError::command(
            "worktree",
            format!("{error}. Recovery failed: {rollback}"),
        )),
        (_, Err(error)) => Err(error),
        (result, Ok(())) => result,
    }
}

impl Checkout {
    fn verify(&self, root: &Path) -> Result<()> {
        if Handle::from_path(root)? != self.handle
            || paths::read_gitfile(&root.join(".git"))? != self.gitfile
        {
            return Err(GitError::command(
                "worktree",
                "the checkout was replaced. Refresh the list.",
            ));
        }
        Ok(())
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

fn record_saved(report: &mut WorktreeRemoveReport, saved: &Path) {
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

/// Git skips empty directories and most permission changes. A preview needs
/// the same metadata as confirmation, without requesting Windows delete access.
pub(super) fn checkout_stamp(root: &Path, prepared: Option<&Backup>) -> Result<u64> {
    match prepared.and_then(|backup| backup.checkout.as_ref()) {
        Some(checkout) => Ok(checkout.tree),
        None => check_tree(root, &mut EntryBudget(MAX_CHECKOUT_ENTRIES)),
    }
}

pub(super) fn check_tree(root: &Path, budget: &mut EntryBudget) -> Result<u64> {
    inspect_tree(root, budget, |path| Ok(fs::symlink_metadata(path)?))
}

fn inspect_tree(
    root: &Path,
    budget: &mut EntryBudget,
    metadata: impl Fn(&Path) -> Result<fs::Metadata>,
) -> Result<u64> {
    let mut stamp = DefaultHasher::new();
    paths::permission_bits(&metadata(root)?).hash(&mut stamp);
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
            // Directory listings on NTFS can lag a save. Read the current
            // attributes without following a symlink.
            let meta = metadata(&path)?;
            path.strip_prefix(root).expect("child").hash(&mut stamp);
            meta.file_type().hash(&mut stamp);
            paths::permission_bits(&meta).hash(&mut stamp);
            meta.len().hash(&mut stamp);
            meta.created().ok().hash(&mut stamp);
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
    let error = inspect_tree(&root, &mut budget, |path| {
        assert_eq!(path, root);
        Ok(fs::symlink_metadata(path)?)
    })
    .unwrap_err();
    assert!(matches!(error, GitError::Unsupported(_)));
    assert_eq!(budget.0, 0);
    assert!(check_tree(&root, &mut EntryBudget(3)).is_ok());
}

#[cfg(not(windows))]
fn check_sharing(path: &Path) -> Result<fs::Metadata> {
    Ok(fs::symlink_metadata(path)?)
}

#[cfg(windows)]
fn check_sharing(path: &Path) -> Result<fs::Metadata> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    // Request DELETE access, never FILE_FLAG_DELETE_ON_CLOSE. A conflicting
    // handle then fails here, while the worktree is still intact.
    let file = fs::OpenOptions::new()
        .access_mode(DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| {
            GitError::command(
                "close the file and retry",
                format!("{} ({e})", path.display()),
            )
        })?;
    Ok(file.metadata()?)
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
