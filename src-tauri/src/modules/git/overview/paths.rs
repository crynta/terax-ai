use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use super::{GitError, Result};
use crate::modules::git::utils::plain_path;

pub(super) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

pub(super) fn same(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        let key = |p: &Path| {
            plain_path(p)
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_lowercase()
        };
        key(a) == key(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

pub(super) fn directory(path: &Path) -> Result<bool> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(GitError::InvalidPath(path.display().to_string()));
    }
    let mut ancestors: Vec<_> = path.ancestors().collect();
    while let Some(p) = ancestors.pop() {
        match fs::symlink_metadata(p) {
            Ok(meta) if is_link(&meta) => return Err(GitError::SymlinkRejected(p.into())),
            Ok(meta) if !meta.is_dir() => {
                return Err(GitError::NotADirectory(p.display().to_string()))
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}

fn read_gitfile(file: &Path) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(file)?;
    if is_link(&meta) || !meta.is_file() || meta.len() > 64 * 1024 {
        return Err(GitError::InvalidPath(file.display().to_string()));
    }
    let mut bytes = Vec::new();
    fs::File::open(file)?
        .take(64 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(GitError::InvalidPath(file.display().to_string()));
    }
    Ok(bytes)
}

fn read_pointer(file: &Path) -> Result<Vec<u8>> {
    let mut bytes = read_gitfile(file)?;
    while matches!(bytes.last(), Some(b'\r' | b'\n')) {
        bytes.pop();
    }
    Ok(bytes)
}

fn pointer(base: &Path, target: &[u8]) -> Result<PathBuf> {
    let invalid = || GitError::InvalidPath(base.display().to_string());
    if target.is_empty() || target.contains(&0) {
        return Err(invalid());
    }
    #[cfg(unix)]
    let target = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(target))
    };
    #[cfg(not(unix))]
    let target = Path::new(std::str::from_utf8(target).map_err(|_| invalid())?);
    let mut path = if target.is_absolute() {
        PathBuf::new()
    } else {
        plain_path(base)
    };
    for part in target.components() {
        match part {
            Component::ParentDir => {
                if !directory(&path)? || !path.pop() {
                    return Err(invalid());
                }
            }
            Component::CurDir => {}
            _ => path.push(part),
        }
    }
    Ok(path)
}

pub(super) fn main_checkout(root: &Path, common: &Path) -> Result<()> {
    let invalid = || GitError::InvalidPath(root.display().to_string());
    if !directory(root)? {
        return Err(invalid());
    }
    let git = root.join(".git");
    let dir = if fs::symlink_metadata(&git)?.is_file() {
        let text = read_pointer(&git)?;
        pointer(root, text.strip_prefix(b"gitdir: ").ok_or_else(invalid)?)?
    } else {
        git
    };
    if !directory(&dir)? || fs::canonicalize(dir)? != common {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn linked_dir(root: &Path, common: &Path) -> Result<PathBuf> {
    let invalid = || GitError::command("worktree", "the Git worktree links do not match");
    if !directory(root)? {
        return Err(invalid());
    }
    let file = root.join(".git");
    let text = read_pointer(&file)?;
    let dir = pointer(root, text.strip_prefix(b"gitdir: ").ok_or_else(invalid)?)?;
    if !dir
        .parent()
        .is_some_and(|p| same(p, &common.join("worktrees")))
        || !directory(&dir)?
    {
        return Err(invalid());
    }
    let back = pointer(&dir, &read_pointer(&dir.join("gitdir"))?)?;
    let shared = pointer(&dir, &read_pointer(&dir.join("commondir"))?)?;
    if !same(&back, &file) || !same(&shared, common) {
        return Err(invalid());
    }
    Ok(dir)
}
