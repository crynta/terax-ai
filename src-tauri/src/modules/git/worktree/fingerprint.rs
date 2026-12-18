//! Status alone cannot tell two edits to the same path apart. Bind the
//! confirmation to the bytes at risk without storing them in the IPC result.

use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read};
use std::path::Path;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::recovery::EntryBudget;
use super::removal::{Evidence, WorktreeLoss};
use super::{
    identical_to_main, is_regenerable, paths, GitError, IgnoredSummary, Result, MAX_IGNORED_SAMPLE,
};

const MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Fingerprint {
    hash: Sha256,
    read: u64,
}

impl Fingerprint {
    pub fn json(&mut self, data: &impl Serialize) -> Result<()> {
        self.bytes(
            &serde_json::to_vec(data)
                .map_err(|e| GitError::command("worktree state", e.to_string()))?,
        );
        Ok(())
    }

    pub fn bytes(&mut self, data: &[u8]) {
        self.hash.update((data.len() as u64).to_le_bytes());
        self.hash.update(data);
    }

    // A replacement can have the same path, branch and contents. The handle
    // identifies the directory by device/inode or volume/file ID.
    pub fn directory(&mut self, path: &Path) -> Result<()> {
        let mut identity = DefaultHasher::new();
        same_file::Handle::from_path(path)?.hash(&mut identity);
        self.json(&(path, identity.finish(), fs::metadata(path)?.created().ok()))
    }

    pub fn file(&mut self, root: &Path, name: &str) -> Result<()> {
        let path = paths::child(root, name)?;
        self.bytes(name.as_bytes());
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.bytes(b"absent");
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        self.bytes(&paths::permission_bits(&meta).to_le_bytes());
        if meta.file_type().is_symlink() {
            self.bytes(b"link");
            self.bytes(fs::read_link(path)?.as_os_str().as_encoded_bytes());
            return Ok(());
        }
        if paths::is_link(&meta) || !meta.is_file() || meta.len() > MAX_BYTES - self.read {
            return Err(GitError::command("cannot verify file", name));
        }
        // Protected paths always require explicit consent. Bind them to
        // filesystem metadata without opening the file or reading its contents.
        if !crate::modules::fs::can_read_contents(&path) {
            self.bytes(b"protected");
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                self.json(&(meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()))?;
            }
            return self.json(&(meta.len(), meta.modified()?, meta.created().ok()));
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let file = options.open(&path)?;
        if !file.metadata()?.is_file() || paths::is_link(&file.metadata()?) {
            return Err(GitError::InvalidPath(name.into()));
        }
        self.bytes(b"file");
        self.hash.update(meta.len().to_le_bytes());
        let copied = io::copy(&mut (&file).take(meta.len() + 1), &mut self.hash)?;
        if copied != meta.len() || file.metadata()?.modified()? != meta.modified()? {
            return Err(GitError::command("file changed while reading", name));
        }
        self.read += copied;
        Ok(())
    }

    pub fn finish(self) -> String {
        format!("{:x}", self.hash.finalize())
    }
}

impl Evidence {
    // ls-files --directory collapses ignored trees. Expand data directories
    // into named files, retaining the existing cache and identical-copy rules.
    pub(super) fn ignored(
        &mut self,
        main: Option<&Path>,
        root: &Path,
        listing: &[u8],
        limit: usize,
    ) -> Result<IgnoredSummary> {
        let mut summary = IgnoredSummary::default();
        self.fingerprint.bytes(listing);
        let mut budget = EntryBudget(limit);
        let mut pending = Vec::new();
        for name in std::str::from_utf8(listing)
            .map_err(|_| GitError::Unsupported("ignored paths must be valid UTF-8"))?
            .split('\0')
            .filter(|s| !s.is_empty())
        {
            budget.take()?;
            pending.push(name.trim_end_matches('/').to_owned());
        }
        while let Some(name) = pending.pop() {
            let path = paths::child(root, &name)?;
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() && !paths::is_link(&meta) {
                if path.join(".git").try_exists()? || super::recovery::bare_repository(&path)? {
                    self.review.nested_repositories.push(name);
                    continue;
                }
                if is_regenerable(&name) {
                    // A cache name is not a guarantee that every descendant
                    // is disposable. Stop on nested repositories or junctions.
                    let stamp = super::recovery::check_tree(&path, &mut budget, |_| Ok(()))?;
                    self.fingerprint.bytes(&stamp.to_le_bytes());
                    summary.regenerable += 1;
                    continue;
                }
                let start = pending.len();
                for child in fs::read_dir(&path)? {
                    budget.take()?;
                    let child = child?
                        .file_name()
                        .into_string()
                        .map_err(|_| GitError::Unsupported("ignored paths must be valid UTF-8"))?;
                    pending.push(format!("{name}/{child}"));
                }
                pending[start..].sort_unstable();
            } else {
                self.fingerprint.file(root, &name)?;
                if main.is_some_and(|main| {
                    crate::modules::fs::can_read_contents(&path)
                        && crate::modules::fs::can_read_contents(&main.join(&name))
                        && identical_to_main(main, root, &name)
                }) {
                    summary.identical += 1;
                } else {
                    summary.total += 1;
                    if summary.sample.len() < MAX_IGNORED_SAMPLE {
                        summary.sample.push(name.clone());
                    }
                    self.review
                        .losses
                        .push(WorktreeLoss::Ignored { path: name });
                }
            }
        }
        Ok(summary)
    }
}
