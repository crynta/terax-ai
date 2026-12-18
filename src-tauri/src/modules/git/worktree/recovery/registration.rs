//! A linked checkout's private index can contain a version that exists neither
//! in HEAD nor on disk in the checkout. Keep a restorable copy across Git's
//! removal of the registration, including when the checkout is already gone.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use same_file::Handle;

use super::objects::RecoveryRefs;
use super::{paths, private_dir, write_missing, GitError, Result};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

// Relative paths sort parents before their children. None is a directory.
type Files = BTreeMap<PathBuf, Option<Vec<u8>>>;

pub(super) struct Registration {
    pub dir: PathBuf,
    files: Files,
    saved: Option<(PathBuf, Handle)>,
    objects: Option<RecoveryRefs>,
}

pub(in crate::modules::git::worktree) fn read_file(path: &Path, len: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?.take(len + 1).read_to_end(&mut data)?;
    if data.len() as u64 != len {
        return Err(GitError::command(
            "Git metadata changed",
            path.display().to_string(),
        ));
    }
    Ok(data)
}

pub(in crate::modules::git::worktree) fn read_files(dir: &Path) -> Result<Files> {
    let mut files = Files::new();
    let mut remaining = MAX_BYTES;
    let mut pending = vec![dir.to_owned()];
    while let Some(folder) = pending.pop() {
        if !paths::directory(&folder)? {
            return Err(GitError::NotADirectory(folder.display().to_string()));
        }
        for item in fs::read_dir(folder)? {
            let item = item?;
            let meta = item.metadata()?;
            if paths::is_link(&meta) || files.len() == MAX_ENTRIES {
                return Err(GitError::Unsupported(
                    "unexpected worktree metadata. Check the Git directory.",
                ));
            }
            let path = item.path();
            let name = path
                .strip_prefix(dir)
                .expect("registration child")
                .to_owned();
            if meta.is_dir() {
                if item.file_name() == "modules" {
                    return Err(GitError::Unsupported(
                        "the worktree contains private submodule data",
                    ));
                }
                files.insert(name, None);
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
                remaining -= meta.len();
                files.insert(name, Some(read_file(&path, meta.len())?));
            }
        }
    }
    Ok(files)
}

impl Registration {
    pub fn read(dir: &Path) -> Result<Self> {
        Ok(Self {
            dir: dir.to_owned(),
            files: read_files(dir)?,
            saved: None,
            objects: None,
        })
    }

    pub fn verify(&self) -> Result<()> {
        if read_files(&self.dir)? != self.files {
            return Err(GitError::command(
                "worktree",
                "Git metadata changed. Refresh the list.",
            ));
        }
        Ok(())
    }

    pub fn persist(&mut self, common: &Path) -> Result<()> {
        // Preserve the depth of worktrees/<id> so a relative commondir
        // still resolves. Never put a backup in Git's worktree list.
        let container = private_dir(common, "terax-recovery-")?;
        let path = container
            .path()
            .join(self.dir.file_name().expect("worktree id"));
        fs::create_dir(&path)?;
        let identity = Handle::from_path(&path)?;
        self.write(&path)?;
        #[cfg(unix)]
        {
            for (name, data) in self.files.iter().rev() {
                if data.is_none() {
                    File::open(path.join(name))?.sync_all()?;
                }
            }
            for dir in [path.as_path(), container.path(), common] {
                File::open(dir)?.sync_all()?;
            }
        }
        self.verify()?;
        let name = container
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(GitError::Unsupported("invalid recovery directory"))?;
        self.objects = Some(RecoveryRefs::protect(common, &path, name)?);
        // A panic or process exit after this point must leave the copy intact.
        let _ = container.keep();
        self.saved = Some((path, identity));
        Ok(())
    }

    pub fn persisted(&self) -> bool {
        self.saved.is_some()
    }

    pub fn restore(&self) -> Result<()> {
        // Check every remaining entry before restoring any removed files.
        if paths::directory(&self.dir)? {
            if read_files(&self.dir)?
                .iter()
                .any(|(path, data)| self.files.get(path) != Some(data))
            {
                return Err(GitError::command(
                    "worktree",
                    "Git metadata changed during recovery. Inspect the saved copy.",
                ));
            }
        } else {
            fs::create_dir_all(&self.dir)?;
        }
        self.write(&self.dir)?;
        self.verify()
    }

    fn write(&self, dir: &Path) -> Result<()> {
        for (name, data) in &self.files {
            let path = dir.join(name);
            if let Some(bytes) = data {
                if !paths::directory(path.parent().expect("registration child"))? {
                    return Err(GitError::InvalidPath(path.display().to_string()));
                }
                write_missing(&path, bytes)?;
            } else if !paths::directory(&path)? {
                fs::create_dir(path)?;
            }
        }
        Ok(())
    }

    // Only discard the files we wrote. A rollback failure, a different
    // directory, or an unexpected file leaves the copy available to the user.
    pub fn finish(mut self, complete: bool) -> (Option<PathBuf>, Option<String>) {
        let retained = self.saved.take().and_then(|(path, identity)| {
            (!complete || self.discard(&path, identity).is_err()).then_some(path)
        });
        let prefix = self.objects.take().and_then(|refs| {
            (retained.is_some() || refs.release().is_err()).then_some(refs.prefix)
        });
        (retained, prefix)
    }

    fn discard(&self, path: &Path, identity: Handle) -> Result<()> {
        if !paths::directory(path)?
            || Handle::from_path(path)? != identity
            || read_files(path)? != self.files
        {
            return Err(GitError::InvalidPath(path.display().to_string()));
        }
        let parent = path.parent().expect("private backup folder");
        let mut children = fs::read_dir(parent)?;
        if !children
            .next()
            .transpose()?
            .is_some_and(|e| e.path() == path)
            || children.next().is_some()
        {
            return Err(GitError::InvalidPath(parent.display().to_string()));
        }
        drop(children);
        drop(identity);
        for (name, data) in self.files.iter().rev() {
            if data.is_none() {
                fs::remove_dir(path.join(name))?;
            } else {
                fs::remove_file(path.join(name))?;
            }
        }
        fs::remove_dir(path)?;
        let _ = fs::remove_dir(parent);
        Ok(())
    }
}
