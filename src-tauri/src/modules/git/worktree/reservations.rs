//! Git reports a detached HEAD while rebasing or bisecting. Those operations
//! still own their original branch, and rebase --update-refs can own others.

use std::{fs, io, path::Path};

use super::{paths, refs, GitError, Result};

const UNKNOWN: &str =
    "cannot verify the branch held by another worktree. Finish its Git operation first.";

pub(super) fn reserved(common: &Path, branch: &str) -> Result<bool> {
    if reserved_in(common, branch)? {
        return Ok(true);
    }
    let area = common.join("worktrees");
    if !paths::directory(&area)? {
        return Ok(false);
    }
    for (index, item) in fs::read_dir(area)?.enumerate() {
        if index >= 4096 {
            return Err(GitError::Unsupported(UNKNOWN));
        }
        let item = item?;
        let meta = item.metadata()?;
        if paths::is_link(&meta) || !meta.is_dir() {
            return Err(GitError::Unsupported(UNKNOWN));
        }
        if reserved_in(&item.path(), branch)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn marker(dir: &Path, name: &str) -> Result<Option<String>> {
    match paths::read_gitfile(&dir.join(name)) {
        Ok(data) => String::from_utf8(data)
            .map(Some)
            .map_err(|_| GitError::Unsupported(UNKNOWN)),
        Err(GitError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn reserved_in(dir: &Path, branch: &str) -> Result<bool> {
    let full = format!("refs/heads/{branch}");
    if let Some(start) = marker(dir, "BISECT_START")? {
        let name = start.trim_end_matches(['\r', '\n']);
        if !refs::is_plausible_ref_name(name) {
            return Err(GitError::Unsupported(UNKNOWN));
        }
        if name == branch || name == full {
            return Ok(true);
        }
    } else if dir.join("BISECT_LOG").try_exists()? {
        return Err(GitError::Unsupported(UNKNOWN));
    }
    for name in ["rebase-apply", "rebase-merge"] {
        let rebase = dir.join(name);
        if !paths::directory(&rebase)? {
            continue;
        }
        let target = marker(&rebase, "head-name")?.ok_or(GitError::Unsupported(UNKNOWN))?;
        let target = target.trim_end_matches(['\r', '\n']);
        if target == full {
            return Ok(true);
        }
        if target != "detached HEAD"
            && !target
                .strip_prefix("refs/heads/")
                .is_some_and(refs::is_plausible_ref_name)
        {
            return Err(GitError::Unsupported(UNKNOWN));
        }
        if let Some(updates) = marker(&rebase, "update-refs")? {
            // Each record is a full ref name followed by its before and after OIDs.
            let mut lines = updates.lines();
            while let Some(reference) = lines.next() {
                if reference == full {
                    return Ok(true);
                }
                if !refs::is_plausible_ref_name(reference)
                    || !(0..2).all(|_| {
                        lines.next().is_some_and(|id| {
                            matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                    })
                {
                    return Err(GitError::Unsupported(UNKNOWN));
                }
            }
        }
    }
    Ok(false)
}
