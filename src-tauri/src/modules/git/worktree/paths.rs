//! Git's worktree list is a set of candidates, not a grant to follow arbitrary
//! paths. Check the checkout and both administrative pointers before deriving one.

use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use super::super::errors::{GitError, Result};
use super::super::utils::plain_path;
use super::WorktreeEntry;

pub(super) fn permission_bits(meta: &Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    }
    #[cfg(not(unix))]
    u32::from(meta.permissions().readonly())
}

pub(in crate::modules::git) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

/// Compare the names themselves. Canonicalizing a caller's path would also
/// accept a symlink to a different worktree.
pub(in crate::modules::git) fn same(a: &Path, b: &Path) -> bool {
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

pub(in crate::modules::git) fn directory(path: &Path) -> Result<bool> {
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

/// Git removes the whole directory, including ignored subdirectories. Protect
/// even a nested registration whose checkout is temporarily offline.
pub(super) fn removal_target<'a>(
    entries: &'a [WorktreeEntry],
    path: &Path,
    common: &Path,
) -> Result<&'a WorktreeEntry> {
    let invalid = |why| GitError::command("git worktree remove", why);
    let mut matching = entries.iter().filter(|e| same(e.location(), path));
    let entry = matching
        .next()
        .ok_or_else(|| invalid("not a worktree of this repository"))?;
    if entry.is_main || entry.bare {
        return Err(invalid("the main worktree cannot be removed"));
    }
    if let Some(error) = &entry.access_error {
        return Err(GitError::command("worktree folder", error));
    }
    let root = Path::new(&entry.path);
    if matching.next().is_some() || !root.is_absolute() || root.file_name().is_none() {
        return Err(invalid("ambiguous worktree location"));
    }
    let contains = |parent: &Path, other: &Path| other.ancestors().any(|a| same(a, parent));
    if contains(common, root)
        || contains(root, common)
        || entries
            .iter()
            .any(|e| e.path != entry.path && contains(root, e.location()))
    {
        return Err(invalid("the folder overlaps Git data or another worktree"));
    }
    if directory(root)? != entry.exists || !directory(common)? {
        return Err(invalid("the checkout moved. Refresh the list."));
    }
    #[cfg(windows)]
    if entry.exists && (!directory(path)? || !same_file::is_same_file(path, root)?) {
        return Err(invalid("the path does not identify this checkout"));
    }
    Ok(entry)
}

/// A Git path may have a symlink at the leaf. Its parents must be directories
/// in this checkout, including for a file which has since been deleted.
pub(in crate::modules::git) fn child(root: &Path, name: &str) -> Result<PathBuf> {
    let relative = Path::new(name);
    if name.is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || (cfg!(windows) && name.contains(':'))
    {
        return Err(GitError::InvalidPath(name.into()));
    }
    let mut path = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if parts.peek().is_some() {
            match fs::symlink_metadata(&path) {
                Ok(meta) if is_link(&meta) => return Err(GitError::SymlinkRejected(path)),
                Ok(meta) if !meta.is_dir() => return Err(GitError::NotADirectory(name.into())),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(root.join(relative)),
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(path)
}

pub(super) fn read_gitfile(file: &Path) -> Result<Vec<u8>> {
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

// Git can store relative pointers. Resolve '..' without walking through a link.
fn pointer(base: &Path, target: &[u8]) -> Result<PathBuf> {
    let invalid = || GitError::InvalidPath(base.display().to_string());
    if target.is_empty() || target.contains(&0) {
        return Err(invalid());
    }
    // Another checkout's backlink can contain arbitrary Unix filename bytes.
    // A lossy conversion can alias a different, valid UTF-8 checkout.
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

pub(in crate::modules::git) fn main_checkout(root: &Path, common: &Path) -> Result<()> {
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

pub(in crate::modules::git) fn linked_dir(root: &Path, common: &Path) -> Result<PathBuf> {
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

/// A missing checkout has no .git file. Still verify the *one* private Git
/// directory that points to it, and inspect its operation/lock markers.
pub(super) fn missing_dir(root: &Path, common: &Path) -> Result<PathBuf> {
    let area = common.join("worktrees");
    if !directory(&area)? || directory(root)? {
        return Err(GitError::InvalidPath(root.display().to_string()));
    }
    let mut matched = None;
    for item in fs::read_dir(area)? {
        let item = item?;
        let meta = item.metadata()?;
        if !meta.is_dir() || is_link(&meta) {
            continue;
        }
        let dir = item.path();
        let target = match read_pointer(&dir.join("gitdir")) {
            Ok(target) => target,
            Err(GitError::Io(e)) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let back = pointer(&dir, &target)?;
        if same(&back, &root.join(".git")) {
            let shared = pointer(&dir, &read_pointer(&dir.join("commondir"))?)?;
            if !same(&shared, common) || matched.is_some() {
                return Err(GitError::command("worktree", "ambiguous registration"));
            }
            matched = Some(dir);
        }
    }
    matched.ok_or_else(|| GitError::command("worktree", "missing registration"))
}
