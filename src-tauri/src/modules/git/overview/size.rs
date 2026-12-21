use std::fs;
use std::path::Path;

use serde::Serialize;

use super::{catalog::CHANGED, paths, GitError, Job, Result, WorkspaceRegistry};

pub(super) const ENTRY_LIMIT: usize = 250_000;
const MAX_PENDING: usize = 4096;
const MAX_DEPTH: usize = 128;
const LIMIT: &str = "The checkout is too large to measure in one scan.";

#[derive(Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSize {
    pub bytes: u64,
    pub files: u64,
}

pub(super) fn measure(
    job: &Job,
    registry: &WorkspaceRegistry,
    root: &Path,
    common: &Path,
    limit: usize,
) -> Result<WorktreeSize> {
    let mut left = limit.min(ENTRY_LIMIT);
    let mut total = WorktreeSize { bytes: 0, files: 0 };
    let mut pending = vec![(root.to_owned(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        job.check()?;
        if !dir.starts_with(root)
            || !registry.is_authorized(&dir)
            || paths::is_link(&fs::symlink_metadata(&dir)?)
            || fs::canonicalize(&dir)? != dir
        {
            return Err(GitError::Unsupported(CHANGED));
        }
        #[cfg(test)]
        super::tests::BEFORE_DESCENT.with(|hook| hook.get()(&dir));
        for item in fs::read_dir(&dir)? {
            job.check()?;
            left = left.checked_sub(1).ok_or(GitError::Unsupported(LIMIT))?;
            let item = item?;
            let path = item.path();
            if item.file_name() == ".git" || path == common {
                continue;
            }
            let meta = fs::symlink_metadata(&path)?;
            if paths::is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                if pending.len() >= MAX_PENDING || depth == MAX_DEPTH {
                    return Err(GitError::Unsupported(LIMIT));
                }
                pending.push((path, depth + 1));
            } else if meta.is_file() {
                total.files += 1;
                total.bytes = total
                    .bytes
                    .checked_add(meta.len())
                    .filter(|bytes| *bytes < (1 << 53))
                    .ok_or(GitError::Unsupported(LIMIT))?;
            }
        }
    }
    Ok(total)
}
