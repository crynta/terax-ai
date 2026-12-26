//! Turn marks as the app runs: agents begin and end turns, and each time the
//! folder they work in is kept as it is. Says when it could not be kept.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};
use terax_control_protocol::orchestration::OrchAgent;
use terax_state::agents::reducer::Agent;
use terax_state::Change;

use super::git::turn_marks::{self, Book, Freeze, GaveUp, Snap, Turn, LIMITS};
use super::git::utils::display_path;
use super::git::{head_commit_opt, open_worktree};
use super::state_stream::StateStream;
use super::workspace::{WorkspaceEnv, WorkspaceRegistry};
use tracker::{Edge, Seen, Tracker};

pub mod commands;
mod tracker;

pub const TOPIC: &str = "turns";
const SLOW: Duration = Duration::from_secs(4);
const MAX_SLOW: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TurnView {
    pub id: u64,
    pub agent: String,
    pub name: Option<String>,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub running: bool,
    /// Its end was not kept, so its changes run on until now.
    pub open_ended: bool,
    pub files: u32,
    /// Other agents with a turn in this folder at the same time.
    pub others: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FolderTurns {
    /// Oldest first.
    pub turns: Vec<TurnView>,
    /// Agents that work in this folder now.
    pub working: Vec<String>,
    pub gave_up: Option<GaveUp>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Type)]
pub struct TurnsTopic {
    pub folders: BTreeMap<String, FolderTurns>,
}

#[derive(Clone)]
struct Active {
    root: String,
    turn: Option<u64>,
    label: String,
}

#[derive(Default)]
struct Folder {
    book: Book,
    gave_up: Option<GaveUp>,
    slow: u32,
    swept: bool,
}

#[derive(Default)]
struct Inner {
    tracker: Tracker,
    waiting: BTreeMap<String, Vec<Edge>>,
    busy: BTreeSet<String>,
    /// Where the turn of every running agent is written down.
    places: BTreeMap<String, String>,
    active: BTreeMap<String, Active>,
    /// By the path the screen uses. On Windows that is not the path on disk.
    folders: BTreeMap<String, Folder>,
}

#[derive(Default)]
pub struct Turns {
    app: OnceLock<AppHandle>,
    inner: Mutex<Inner>,
}

fn label(agent: &str, name: Option<&str>) -> String {
    if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
        return name.to_owned();
    }
    let mut letters = agent.chars();
    letters.next().map_or_else(
        || "Agent".into(),
        |first| first.to_uppercase().chain(letters).collect(),
    )
}

fn views(book: &Book, active: &BTreeSet<u64>) -> Vec<TurnView> {
    let end = |t: &Turn| match t.ended_at {
        Some(at) => at,
        None if active.contains(&t.id) => u64::MAX,
        None => t.started_at,
    };
    book.turns
        .iter()
        .map(|turn| {
            let mut others: Vec<String> = book
                .turns
                .iter()
                .filter(|o| o.id != turn.id && o.started_at < end(turn) && turn.started_at < end(o))
                .map(|o| label(&o.agent, o.name.as_deref()))
                .collect();
            others.sort();
            others.dedup();
            let running = active.contains(&turn.id);
            TurnView {
                id: turn.id,
                agent: turn.agent.clone(),
                name: turn.name.clone(),
                started_at: turn.started_at,
                ended_at: turn.ended_at,
                running,
                open_ended: !running && turn.end.is_none(),
                files: turn.files,
                others,
            }
        })
        .collect()
}

impl Inner {
    fn turns_in(&self, root: &str, folder: &Folder) -> FolderTurns {
        let here: Vec<&Active> = self.active.values().filter(|a| a.root == root).collect();
        let ids = here.iter().filter_map(|a| a.turn).collect();
        FolderTurns {
            turns: views(&folder.book, &ids),
            working: here.iter().map(|a| a.label.clone()).collect(),
            gave_up: folder.gave_up,
        }
    }

    fn topic(&self) -> TurnsTopic {
        let folders = self
            .folders
            .iter()
            .map(|(root, folder)| (root.clone(), self.turns_in(root, folder)))
            .collect();
        TurnsTopic { folders }
    }

    /// Files an edge under the folder it belongs to. The end of a turn goes
    /// where its beginning went, even when the agent moved on.
    fn file(&mut self, edge: Edge) -> Option<String> {
        let place = match &edge {
            Edge::Began { key, who, .. } => {
                let place = who
                    .cwd
                    .clone()
                    .unwrap_or_else(|| format!("leaf:{}", who.leaf.unwrap_or_default()));
                self.places.insert(key.clone(), place.clone());
                place
            }
            Edge::Ended { key, .. } => self.places.remove(key)?,
        };
        self.waiting.entry(place.clone()).or_default().push(edge);
        self.busy.insert(place.clone()).then_some(place)
    }
}

struct Outcome {
    root: String,
    book: Option<Book>,
    gave_up: Option<GaveUp>,
    slow: bool,
}

impl Turns {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start(&self, app: AppHandle) {
        let _ = self.app.set(app);
    }

    fn publish(&self) {
        let Some(app) = self.app.get() else { return };
        // Holding the lock keeps two publications in order.
        let inner = self.lock();
        app.state::<StateStream>()
            .publish(TOPIC, Change::Replace(serde_json::json!(inner.topic())));
    }

    pub fn pane(&self, pty: u32, agent: Option<&Agent>) {
        self.push(|tracker, at| tracker.pane(pty, agent.map(Seen::pane), at));
    }

    pub fn workers<'a>(&self, agents: impl Iterator<Item = &'a OrchAgent>) {
        self.push(|tracker, at| tracker.workers(agents, at));
    }

    fn push(&self, see: impl FnOnce(&mut Tracker, u64) -> Vec<Edge>) {
        let Some(app) = self.app.get() else { return };
        let mut inner = self.lock();
        let edges = see(&mut inner.tracker, turn_marks::now_ms());
        for edge in edges {
            if let Some(place) = inner.file(edge) {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    app.state::<StateStream>().turns.drain(&app, &place);
                });
            }
        }
    }

    fn drain(&self, app: &AppHandle, place: &str) {
        loop {
            let edges = {
                let mut inner = self.lock();
                match inner.waiting.remove(place) {
                    Some(edges) => edges,
                    None => {
                        inner.busy.remove(place);
                        return;
                    }
                }
            };
            self.keep(&app.state::<WorkspaceRegistry>(), app, place, edges);
            self.publish();
        }
    }

    fn keep(&self, registry: &WorkspaceRegistry, app: &AppHandle, place: &str, edges: Vec<Edge>) {
        let Some(cwd) = folder_of(app, place) else {
            return;
        };
        if let Some(outcome) = self.write_down(registry, &cwd, edges) {
            let mut inner = self.lock();
            let folder = inner.folders.entry(outcome.root).or_default();
            if let Some(book) = outcome.book {
                folder.book = book;
            }
            folder.gave_up = outcome.gave_up;
            folder.slow = if outcome.slow { folder.slow + 1 } else { 0 };
        }
    }

    /// One snapshot answers for everything that happened up to now.
    fn write_down(
        &self,
        registry: &WorkspaceRegistry,
        cwd: &str,
        edges: Vec<Edge>,
    ) -> Option<Outcome> {
        // A folder that is not in Git, or not open in Terax, has no marks.
        let repo = open_worktree(registry, cwd, &WorkspaceEnv::Local).ok()?;
        let root = display_path(&repo.local_path);
        let tired = {
            let mut inner = self.lock();
            let folder = inner.folders.entry(root.clone()).or_default();
            let sweep = !std::mem::replace(&mut folder.swept, true);
            let tired = folder.slow >= MAX_SLOW;
            drop(inner);
            if sweep {
                if let Err(error) = turn_marks::drop_orphans(&repo) {
                    log::warn!("could not clean up turn marks: {error}");
                }
            }
            tired
        };
        let (snap, gave_up, slow) = if tired {
            (None, Some(GaveUp::Slow), true)
        } else {
            match turn_marks::freeze(&repo, LIMITS) {
                Ok(Freeze::Taken { snap, took }) => (Some(snap), None, took > SLOW),
                Ok(Freeze::GaveUp(reason)) => (None, Some(reason), reason == GaveUp::Slow),
                Err(error) => {
                    log::warn!("could not keep a turn: {error}");
                    (None, None, false)
                }
            }
        };
        let head = head_commit_opt(&repo).ok().flatten();
        let mut book = None;
        for edge in edges {
            match edge {
                Edge::Began { key, who, at } => {
                    let turn = snap.as_ref().and_then(|snap| {
                        let (written, id) = turn_marks::update(&repo, |book| {
                            begin(book, &who, at, snap, head.as_deref())
                        })
                        .inspect_err(|e| log::warn!("could not keep a turn: {e}"))
                        .ok()?;
                        book = Some(written);
                        Some(id)
                    });
                    self.lock().active.insert(
                        key,
                        Active {
                            root: root.clone(),
                            turn,
                            label: label(&who.agent, who.name.as_deref()),
                        },
                    );
                }
                Edge::Ended { key, at } => {
                    let Some(id) = self.lock().active.remove(&key).and_then(|a| a.turn) else {
                        continue;
                    };
                    let files = snap.as_ref().map(|snap| {
                        let start = turn_marks::read(&repo)?.turn(id).map(|t| t.start.clone());
                        start.map_or(Ok(0), |start| {
                            turn_marks::changed_files(&repo, &start, snap)
                        })
                    });
                    let end = match files {
                        Some(Ok(files)) => snap.clone().map(|snap| (snap, files)),
                        _ => None,
                    };
                    match turn_marks::update(&repo, |book| finish(book, id, at, end.as_ref())) {
                        Ok((written, ())) => book = Some(written),
                        Err(error) => log::warn!("could not keep a turn: {error}"),
                    }
                }
            }
        }
        Some(Outcome {
            root,
            book,
            gave_up,
            slow,
        })
    }

    /// Takes over what was read from a folder, so its turns show before an agent
    /// runs there.
    pub fn remember(&self, root: &str, book: Book) -> FolderTurns {
        let (changed, turns) = {
            let mut inner = self.lock();
            let folder = inner.folders.entry(root.to_owned()).or_default();
            // A turn may have been written down since this was read.
            let newer = book.last_id >= folder.book.last_id && book != folder.book;
            if newer {
                folder.book = book;
            }
            (newer, inner.turns_in(root, &inner.folders[root]))
        };
        if changed {
            self.publish();
        }
        turns
    }

    /// Agents that have a turn in this folder right now.
    pub fn working(&self, registry: &WorkspaceRegistry, root: &str) -> Vec<String> {
        let Ok(repo) = open_worktree(registry, root, &WorkspaceEnv::Local) else {
            return Vec::new();
        };
        let root = display_path(&repo.local_path);
        let inner = self.lock();
        let mut names: Vec<String> = inner
            .active
            .values()
            .filter(|a| a.root == root)
            .map(|a| a.label.clone())
            .collect();
        names.sort();
        names
    }
}

fn begin(book: &mut Book, who: &Seen, at: u64, snap: &Snap, head: Option<&str>) -> u64 {
    let id = book.next_id();
    book.turns.push(Turn {
        id,
        agent: who.agent.clone(),
        name: who.name.clone(),
        started_at: at,
        start: snap.clone(),
        head: head.map(str::to_owned),
        ..Turn::default()
    });
    id
}

/// A turn that changed no file is forgotten: there is nothing to look at.
fn finish(book: &mut Book, id: u64, at: u64, end: Option<&(Snap, u32)>) {
    if matches!(end, Some((_, 0))) {
        book.turns.retain(|t| t.id != id);
        return;
    }
    if let Some(turn) = book.turns.iter_mut().find(|t| t.id == id) {
        turn.ended_at = Some(at);
        if let Some((snap, files)) = end {
            turn.end = Some(snap.clone());
            turn.files = *files;
        }
    }
}

fn folder_of(app: &AppHandle, place: &str) -> Option<String> {
    let Some(leaf) = place.strip_prefix("leaf:") else {
        return Some(place.to_owned());
    };
    app.state::<super::workspace_state::WorkspaceService>()
        .pane_folder(leaf.parse().ok()?)
}

#[cfg(test)]
#[path = "tests/turns.rs"]
mod tests;
