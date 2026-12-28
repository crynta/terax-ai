use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use same_file::Handle;

use super::objects::RecoveryRefs;
use super::WorktreeRemovalReview;
use super::{paths, private_dir, rename_exclusive, require_absent, GitError, Result};
use crate::modules::git::worktree::reflog;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

type Files = BTreeMap<PathBuf, Option<Vec<u8>>>;

pub(super) struct Registration {
    pub dir: PathBuf,
    files: Files,
    identity: Handle,
    saved: Option<PathBuf>,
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
            identity: Handle::from_path(dir)?,
            files: read_files(dir)?,
            saved: None,
            objects: None,
        })
    }

    fn unchanged(&self) -> Result<bool> {
        Ok(paths::directory(&self.dir)?
            && Handle::from_path(&self.dir)? == self.identity
            && read_files(&self.dir)? == self.files)
    }

    pub fn verify(&self) -> Result<()> {
        if !self.unchanged()? {
            return Err(GitError::command(
                "worktree",
                "Git metadata changed. Refresh the list.",
            ));
        }
        Ok(())
    }

    pub fn persist(&mut self, common: &Path, review: &WorktreeRemovalReview) -> Result<bool> {
        let container = private_dir(common, "terax-recovery-")?;
        let path = container
            .path()
            .join(self.dir.file_name().expect("worktree id"));
        let name = container
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(GitError::Unsupported("invalid recovery directory"))?;
        if !self.unchanged()? {
            return Ok(false);
        }
        self.objects = RecoveryRefs::protect(common, &self.dir, name, review)?;
        if self.objects.is_none() {
            return Ok(false);
        }
        self.detach(container, path)
    }

    fn detach(&mut self, container: tempfile::TempDir, path: PathBuf) -> Result<bool> {
        let parent = container.keep();
        if let Err(e) = rename_exclusive(&self.dir, &path) {
            let _ = fs::remove_dir(parent);
            return Err(e.into());
        }
        self.saved = Some(path.clone());
        #[cfg(unix)]
        for dir in [
            parent.as_path(),
            self.dir.parent().expect("worktrees"),
            parent.parent().expect("common Git directory"),
        ] {
            File::open(dir)?.sync_all()?;
        }
        if !paths::directory(&path)? || Handle::from_path(&path)? != self.identity {
            return Err(GitError::command("worktree", "the Git directory changed"));
        }
        require_absent(&self.dir)?;
        Ok(read_files(&path)? == self.files)
    }

    pub fn restore(&mut self) -> Result<()> {
        let Some(path) = &self.saved else {
            return Ok(());
        };
        if !paths::directory(path)? || Handle::from_path(path)? != self.identity {
            return Err(GitError::command(
                "worktree",
                "the recovery directory was replaced",
            ));
        }
        let parent = self.dir.parent().expect("worktrees");
        if !paths::directory(parent)? {
            fs::create_dir(parent)?;
        }
        rename_exclusive(path, &self.dir)?;
        let _ = fs::remove_dir(path.parent().expect("recovery folder"));
        self.saved = None;
        Ok(())
    }

    pub fn finish(self, complete: bool, review: &mut WorktreeRemovalReview) -> Result<()> {
        if let Some(path) = &self.saved {
            if !complete {
                return self.retain(path, review);
            }
            if let Err(error) = self.discard(path) {
                self.retain(path, review)?;
                return Err(GitError::command(
                    "check the remaining recovery data",
                    error.to_string(),
                ));
            }
        }
        if let Some(refs) = self.objects {
            if let Err(error) = refs.release() {
                review.recovery_ref_prefix = Some(refs.prefix);
                return Err(error);
            }
        }
        Ok(())
    }

    fn retain(&self, path: &Path, review: &mut WorktreeRemovalReview) -> Result<()> {
        review.metadata_path = Some(crate::modules::git::utils::display_path(path));
        let Some(refs) = &self.objects else {
            return Ok(());
        };
        review.recovery_ref_prefix = Some(refs.prefix.clone());
        if !paths::directory(path)? || Handle::from_path(path)? != self.identity {
            return Err(GitError::InvalidPath(path.display().to_string()));
        }
        let current = read_files(path)?;
        let changed = |name: &str| self.files.get(Path::new(name)) != current.get(Path::new(name));
        if ["commondir", "gitdir", "config.worktree"]
            .into_iter()
            .any(changed)
        {
            return Err(GitError::command("worktree", "Git recovery paths changed"));
        }
        if current == self.files {
            return Ok(());
        }
        let mut tips = BTreeSet::new();
        for (name, data) in &current {
            if !name.starts_with("logs") {
                continue;
            }
            if let Some(log) = data {
                let old = self
                    .files
                    .get(name)
                    .and_then(Option::as_deref)
                    .unwrap_or_default();
                reflog::collect(log.strip_prefix(old).unwrap_or(log), &mut tips)?;
            }
        }
        refs.keep_late_objects(path, tips)
    }

    fn discard(&self, path: &Path) -> Result<()> {
        if !paths::directory(path)?
            || Handle::from_path(path)? != self.identity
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
        #[cfg(windows)]
        for name in self.files.keys() {
            super::check_sharing(&path.join(name))?;
        }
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

#[test]
fn an_index_update_that_wins_the_rename_is_restored_intact() {
    use crate::modules::git::testutil::{git_in, scratch, TestRepo};

    let repo = TestRepo::new();
    let (_temp, home) = scratch();
    let root = home.join("late-writer");
    repo.git(&["worktree", "add", "-qb", "topic", root.to_str().unwrap()]);
    let common = repo.root.join(".git");
    let dir = paths::linked_dir(&root, &common).unwrap();
    let mut registration = Registration::read(&dir).unwrap();
    let container = private_dir(&common, "terax-recovery-").unwrap();
    let saved = container.path().join(dir.file_name().unwrap());

    registration.verify().unwrap();
    fs::write(root.join("README.md"), "last staged version\n").unwrap();
    git_in(&root, &["add", "--", "README.md"]);
    fs::write(root.join("README.md"), "on disk\n").unwrap();
    assert!(!registration.detach(container, saved.clone()).unwrap());
    assert!(!dir.exists());

    // Another checkout can claim this name before rollback.
    fs::create_dir(&dir).unwrap();
    assert!(registration.restore().is_err());
    assert!(saved.join("index").is_file());
    fs::remove_dir(&dir).unwrap();
    registration.restore().unwrap();
    assert!(!saved.exists());
    assert_eq!(
        git_in(&root, &["show", ":README.md"]),
        "last staged version\n"
    );
    assert_eq!(fs::read(root.join("README.md")).unwrap(), b"on disk\n");
}
