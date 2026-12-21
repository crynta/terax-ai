//! inotify (Linux) and ReadDirectoryChangesW (Windows) backend via notify.
//! Both are real non-recursive per-directory watches, so only the directories
//! the frontend asked for are registered.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use notify::event::ModifyKind;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::plan::{self, Batch, DirSet, ListingChange, WatchSet};
use super::{Backend, Replacement, Sink};
use crate::modules::fs::to_canon;

pub struct Notify {
    watcher: RecommendedWatcher,
    watched: HashSet<PathBuf>,
}

fn listing_change(event: &Event) -> ListingChange {
    let content_only = matches!(event.kind, EventKind::Modify(ModifyKind::Data(_)))
        && !event.need_rescan()
        && event.paths.iter().all(|path| {
            !matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some(".gitignore" | ".ignore")
            )
        });
    ListingChange {
        content_only,
        forced: !content_only,
    }
}

pub(super) fn changes(event: &Event, dirs: &DirSet) -> Batch {
    let mut batch = Batch {
        listing: listing_change(event),
        ..Batch::default()
    };
    if event.need_rescan() {
        batch.dirs = dirs
            .iter()
            .filter_map(|dir| String::from_utf8(dir.clone()).ok())
            .collect();
        return batch;
    }
    let structural = matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    );
    for path in &event.paths {
        let key = to_canon(path);
        if structural && dirs.contains(key.as_bytes()) {
            batch.subtrees.push(key);
            continue;
        }
        if let Some(dir) = plan::owning_dir(&key, dirs) {
            if !batch.dirs.contains(&dir) {
                batch.dirs.push(dir);
            }
        }
    }
    batch
}

impl Notify {
    pub fn new(sink: Sink) -> Result<Self, String> {
        let watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                let Ok(event) = result else { return };
                if matches!(event.kind, EventKind::Access(_)) && !event.need_rescan() {
                    return;
                }
                sink.send(changes(&event, &sink.dirs()));
            },
            Config::default(),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            watcher,
            watched: HashSet::new(),
        })
    }
}

impl Backend for Notify {
    fn covers(&self, dirs: &[PathBuf]) -> bool {
        let complete = dirs.iter().all(|dir| self.watched.contains(dir));
        #[cfg(windows)]
        if !complete {
            let keys: HashSet<_> = self.watched.iter().map(to_canon).collect();
            return dirs.iter().all(|dir| keys.contains(&to_canon(dir)));
        }
        complete
    }

    fn rewatch(&mut self, dir: &Path) -> Replacement {
        if self.watched.remove(dir) {
            let _ = self.watcher.unwatch(dir);
        }
        let current = match dir.canonicalize() {
            Ok(path) => path,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Replacement::Removed
            }
            Err(_) => return Replacement::Blocked,
        };
        #[cfg(windows)]
        let same = to_canon(&current) == to_canon(dir);
        #[cfg(not(windows))]
        let same = current == dir;
        if !same || !current.is_dir() {
            return Replacement::Removed;
        }
        match self.watcher.watch(dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                self.watched.insert(dir.to_owned());
                Replacement::Watching
            }
            Err(e) => {
                log::debug!("fs_watch add {} failed: {e}", dir.display());
                Replacement::Uncovered
            }
        }
    }

    fn sync(&mut self, set: &WatchSet) {
        let wanted: HashSet<&Path> = set.dir_paths().collect();
        self.watched.retain(|dir| {
            if wanted.contains(dir.as_path()) {
                return true;
            }
            let _ = self.watcher.unwatch(dir);
            false
        });
        for dir in wanted {
            if !self.watched.contains(dir) {
                let _ = self.rewatch(dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{DataChange, Flag, RenameMode};

    #[test]
    fn a_registered_child_does_not_invent_a_touch_in_another_checkout() {
        let dirs: DirSet = ["/repo", "/repo/ignored"]
            .into_iter()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        let event = Event::new(EventKind::Remove(notify::event::RemoveKind::Folder))
            .add_path("/repo/ignored".into());
        let batch = changes(&event, &dirs);
        assert!(batch.dirs.is_empty());
        assert_eq!(batch.subtrees, ["/repo/ignored"]);
    }

    #[test]
    fn only_structural_events_for_registered_directories_replace_watches() {
        let dirs: DirSet = ["/repo", "/repo/old", "/repo/new"]
            .into_iter()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        let rename = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path("/repo/old".into())
            .add_path("/repo/new".into());
        let batch = changes(&rename, &dirs);
        assert_eq!(batch.subtrees, ["/repo/old", "/repo/new"]);
        assert!(batch.dirs.is_empty());
        for kind in [
            EventKind::Create(notify::event::CreateKind::Any),
            EventKind::Remove(notify::event::RemoveKind::Any),
        ] {
            let batch = changes(&Event::new(kind).add_path("/repo/new".into()), &dirs);
            assert_eq!(batch.subtrees, ["/repo/new"]);
            let file = changes(&Event::new(kind).add_path("/repo/new/file".into()), &dirs);
            assert_eq!(file.dirs, ["/repo/new"]);
            assert!(file.subtrees.is_empty());
        }
        let data = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
            .add_path("/repo/new".into());
        assert!(changes(&data, &dirs).subtrees.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn redirected_registration_stays_uncovered_across_sync_and_can_be_restored() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let slot = root.join("slot");
        let old = root.join("old");
        std::fs::create_dir(&slot).unwrap();
        let mut set = WatchSet::default();
        assert!(set.add_dir(to_canon(&slot), slot.clone()));
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut backend = Notify::new(Sink {
            tx,
            dirs: Default::default(),
            index: Default::default(),
        })
        .unwrap();
        backend.sync(&set);
        let paths = std::slice::from_ref(&slot);
        assert!(backend.covers(paths));
        std::fs::rename(&slot, &old).unwrap();
        std::os::unix::fs::symlink(&old, &slot).unwrap();
        assert_eq!(backend.rewatch(&slot), Replacement::Removed);
        assert!(!backend.covers(paths));
        assert!(set.add_dir(to_canon(&root), root.clone()));
        backend.sync(&set);
        assert!(!backend.covers(paths));
        std::fs::remove_file(&slot).unwrap();
        std::fs::create_dir(&slot).unwrap();
        assert_eq!(backend.rewatch(&slot), Replacement::Watching);
        assert!(backend.covers(paths));
    }

    #[cfg(windows)]
    #[test]
    fn a_verbatim_editor_registration_covers_the_git_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(dir.path()).unwrap();
        let key = to_canon(&path);
        let mut set = WatchSet::default();
        assert!(set.add_dir(key.clone(), path));
        assert!(!set.add_dir(key.clone(), PathBuf::from(&key)));
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut backend = Notify::new(Sink {
            tx,
            dirs: Default::default(),
            index: Default::default(),
        })
        .unwrap();
        backend.sync(&set);
        assert!(backend.covers(&[PathBuf::from(&key)]));
        assert!(!backend.covers(&[dir.path().join("unwatched")]));
    }

    #[test]
    fn only_certain_non_ignore_content_edits_skip_listing_checks() {
        let edit = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
            .add_path(PathBuf::from("/root/file.txt"));
        assert!(listing_change(&edit).content_only);
        for name in [".gitignore", ".ignore"] {
            let ignore = Event::new(edit.kind).add_path(PathBuf::from("/root").join(name));
            assert!(listing_change(&ignore).forced);
        }
        let rename = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)));
        assert!(listing_change(&rename).forced);
        assert!(listing_change(&Event::new(EventKind::Any)).forced);
        assert!(listing_change(&edit.set_flag(Flag::Rescan)).forced);
    }
}
