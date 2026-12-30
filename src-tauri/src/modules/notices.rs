//! What Terax could not read or save. The main window shows each until it is
//! dismissed or no longer true.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use specta::Type;
use terax_orchestrator::journal::{Journal, SetAside, Store};
use terax_state::Change;

const TOPIC: &str = "notices";

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    id: String,
    title: String,
    text: String,
    /// The file that was kept, to show it in its folder.
    path: Option<String>,
}

type Publish = Box<dyn Fn(&'static str, Change) + Send + Sync>;

struct Notices {
    publish: Option<Publish>,
    shown: Vec<Notice>,
    unsaved: BTreeSet<&'static str>,
}

static NOTICES: Mutex<Notices> = Mutex::new(Notices {
    publish: None,
    shown: Vec::new(),
    unsaved: BTreeSet::new(),
});

fn notices() -> MutexGuard<'static, Notices> {
    NOTICES.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Notices {
    fn send(&self) {
        if let Some(publish) = &self.publish {
            publish(TOPIC, Change::Replace(serde_json::json!(self.shown)));
        }
    }

    fn set(&mut self, notice: Notice) {
        self.shown.retain(|n| n.id != notice.id);
        self.shown.push(notice);
        self.send();
    }
}

pub(crate) fn install(publish: impl Fn(&'static str, Change) + Send + Sync + 'static) {
    let mut notices = notices();
    notices.publish = Some(Box::new(publish));
    notices.send();
}

fn describe(what: &'static str, kept: &SetAside) -> Notice {
    let file = Path::new(&kept.path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let reason = if kept.newer {
        "A newer Terax saved this file, so this version started without it."
    } else {
        "The saved file is damaged, so Terax started without it."
    };
    Notice {
        id: format!("kept:{what}"),
        title: format!("Could not open your {what}"),
        text: format!("{reason} Nothing was deleted. The file is kept as {file}."),
        path: Some(kept.path.clone()),
    }
}

pub(crate) fn kept(what: &'static str, kept: &SetAside) {
    let notice = describe(what, kept);
    notices().set(notice);
}

/// A saved file that this version cannot use moves out of the way.
pub(crate) fn set_aside(what: &'static str, file: &Path, newer: bool) -> std::io::Result<()> {
    let path = Journal(file.to_owned()).set_aside(if newer { "newer" } else { "damaged" })?;
    log::error!("Could not use the saved {what}. The file is kept as {path}");
    kept(what, &SetAside { path, newer });
    Ok(())
}

pub(crate) fn unreadable(what: &'static str, reason: &str) {
    notices().set(Notice {
        id: format!("unreadable:{what}"),
        title: format!("Could not open your {what}"),
        text: format!(
            "Terax may not read the saved file ({reason}). It is unchanged, and Terax saves nothing new there until you open it again."
        ),
        path: None,
    });
}

pub(crate) fn restored_folders() {
    notices().set(Notice {
        id: "restored-folders".into(),
        title: "A saved folder is gone".into(),
        text: "Check the working directory in your restored terminals before running commands."
            .into(),
        path: None,
    });
}

pub(crate) fn folder_gone(path: &str) {
    notices().set(Notice {
        id: format!("folder:{path}"),
        title: "A folder is gone".into(),
        text: format!("{path} no longer exists, so its terminal opened in your home folder."),
        path: None,
    });
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn notice_dismiss(id: String) -> Result<(), String> {
    let mut notices = notices();
    notices.shown.retain(|n| n.id != id);
    notices.send();
    Ok(())
}

/// Several parts save on their own. They all share one line.
pub(crate) fn unsaved(part: &'static str, failed: bool) {
    let mut notices = notices();
    let before = notices.unsaved.is_empty();
    if failed {
        notices.unsaved.insert(part);
    } else {
        notices.unsaved.remove(part);
    }
    match (before, notices.unsaved.is_empty()) {
        (true, false) => notices.set(Notice {
            id: "unsaved".into(),
            title: "Terax cannot save right now".into(),
            text: "Free some space on your disk before you quit. Terax keeps trying and holds new results until then.".into(),
            path: None,
        }),
        (false, true) => {
            notices.shown.retain(|n| n.id != "unsaved");
            notices.send();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_used_is_named_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("terax-spaces.json");
        for newer in [false, true] {
            std::fs::write(&file, b"old").unwrap();
            let kept = SetAside {
                path: Journal(file.clone())
                    .set_aside(if newer { "newer" } else { "damaged" })
                    .unwrap(),
                newer,
            };
            assert!(!file.exists());
            assert_eq!(std::fs::read(&kept.path).unwrap(), b"old");
            let notice = describe("tabs", &kept);
            assert!(notice.text.contains("terax-spaces."), "{}", notice.text);
            assert_eq!(notice.text.contains("newer Terax"), newer);
        }
    }

    #[test]
    fn one_line_stays_until_every_part_can_save_again() {
        let shown = || notices().shown.iter().filter(|n| n.id == "unsaved").count();
        unsaved("agents", true);
        unsaved("tabs", true);
        assert_eq!(shown(), 1);
        unsaved("agents", false);
        assert_eq!(shown(), 1);
        unsaved("tabs", false);
        assert_eq!(shown(), 0);
    }
}
