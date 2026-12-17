//! Git can discard a worktree's registration even when it fails to remove
//! all its files. Keep only the private Git metadata until the command exits.
//! Recovery never deletes files, overwrites a new registration or retries by
//! recursively deleting a directory that Git no longer lists.

use std::fs::{self, File, OpenOptions};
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

pub(super) struct Backup {
    checkout: Handle,
    dir: PathBuf,
    gitfile: Vec<u8>,
    files: Vec<(PathBuf, Vec<u8>)>,
}

impl Backup {
    pub fn prepare(root: &Path, dir: &Path) -> Result<Self> {
        let checkout = Handle::from_path(root)?;
        check_tree(root, check_sharing)?;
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
            dir: dir.to_owned(),
            gitfile,
            files,
        })
    }

    pub fn verify(&self, root: &Path, common: &Path) -> Result<()> {
        if paths::linked_dir(root, common)? != self.dir
            || Handle::from_path(root)? != self.checkout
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
    if verify_or_missing(path, bytes)? {
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)?
            .write_all(bytes)?;
    }
    Ok(())
}

pub(super) fn check_tree(root: &Path, check: impl Fn(&Path) -> Result<()>) -> Result<()> {
    check(root)?;
    let mut pending = vec![root.to_owned()];
    while let Some(folder) = pending.pop() {
        if !paths::directory(&folder)? {
            return Err(GitError::NotADirectory(folder.display().to_string()));
        }
        for item in fs::read_dir(&folder)? {
            let item = item?;
            let path = item.path();
            let meta = item.metadata()?;
            if item.file_name().eq_ignore_ascii_case(".git") && folder != root {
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
    Ok(())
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
    OpenOptions::new()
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
