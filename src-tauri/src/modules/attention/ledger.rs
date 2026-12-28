use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};
use AttentionKind::*;

const MONTH: u64 = 30 * 86_400_000;
const LIMIT: usize = 500;

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Book {
    pub seq: u64,
    pub rows: BTreeMap<String, Row>,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Row {
    pub project: String,
    pub at: u64,
    pub changed: u64,
    pub version: u64,
    pub seen: u64,
    pub answer_at: u64,
    pub source_turn: u64,
    pub run: u64,
    pub failures: BTreeMap<AttentionKind, u64>,
    pub dismissed: BTreeMap<AttentionKind, u64>,
    pub waiting: Option<(AttentionKind, u64)>,
    pub flags: Vec<Flag>,
    pub flag_turn: Option<(u64, u64)>,
    pub muted: bool,
    pub lead: Option<String>,
    pub workers: BTreeMap<String, u64>,
    #[serde(skip)]
    pub quote: Option<String>,
    #[serde(skip)]
    pub prompt: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Flag {
    pub kind: AttentionKind,
    pub text: String,
    pub at: u64,
}

#[derive(PartialEq, Eq, Clone)]
pub(crate) struct Live {
    pub project: String,
    pub cwd: Option<String>,
    pub target: AttentionTarget,
    // A linked prompt replaces the jump target, but still belongs to this tab and PTY.
    pub pane: Option<(u32, u32)>,
    pub name: String,
    pub working: Option<u64>,
    pub checked: bool,
    pub received: bool,
    pub turn: (u64, u64),
    pub lead: Option<String>,
}

// A worker's tab is a view, not the owner of the managed prompt. Keep only the
// terminal's latest waiting state for handoff, outside the persisted book.
pub(crate) struct WorkerView {
    pub tab: u32,
    pub pty: u32,
    pub report: TerminalReport,
}

pub(crate) enum TerminalReport {
    Unknown,
    Clear,
    /// A terminal wait arrived before the connector reported a prompt.
    Visible,
    Waiting {
        key: String,
        live: Box<Live>,
        waiting: (AttentionKind, u64),
        prompt: Option<String>,
    },
}

struct Undo {
    token: u64,
    at: Instant,
    changes: Vec<Skipped>,
}
struct Skipped {
    key: String,
    seen: u64,
    version: u64,
    workers: BTreeMap<String, u64>,
}

#[derive(Default)]
pub(crate) struct Ledger {
    pub book: Book,
    background: BTreeMap<String, AttentionLine>,
    pub live: BTreeMap<String, Live>,
    /// Worker to the terminal that shows it. The worker's own line speaks for both.
    pub views: BTreeMap<String, WorkerView>,
    /// Tab to project.
    pub tabs: BTreeMap<u32, String>,
    /// Tab to folder and the root of its space.
    pub places: BTreeMap<u32, (Option<String>, String)>,
    /// Folder to the repository it belongs to, null when there is none.
    roots: BTreeMap<String, Option<String>>,
    pub unplaced: BTreeSet<String>,
    pub focused: Option<u32>,
    pub window_focused: bool,
    pub away: Option<u64>,
    pub hidden: bool,
    pub cursor: u64,
    pub dirty: bool,
    pub refresh: bool,
    undo: VecDeque<Undo>,
}

impl Row {
    fn needs(&self) -> bool {
        self.waiting.is_some()
            || !self.failures.is_empty()
            || (!self.flags.is_empty() && self.lead.is_none())
    }
    fn new_answer(&self) -> bool {
        self.version > self.seen && self.lead.is_none()
    }
    fn open(&self) -> bool {
        self.needs() || self.new_answer()
    }
    pub fn fail(&mut self, kind: AttentionKind, at: u64) -> bool {
        if self.dismissed.get(&kind) == Some(&at) || self.failures.get(&kind) == Some(&at) {
            return false;
        }
        self.failures.insert(kind, at);
        true
    }
    pub fn answer(&mut self, turn: u64, at: u64, quote: Option<String>, focused: bool) -> bool {
        if turn <= self.source_turn {
            return false;
        }
        self.source_turn = turn;
        self.version += 1;
        self.answer_at = at;
        self.quote = quote;
        if focused {
            self.seen = self.version;
            self.workers.clear();
        }
        true
    }
    pub fn written(&mut self) -> bool {
        let had_flags = !self.flags.is_empty();
        self.flags.clear();
        had_flags
    }
    fn line_id(&self, key: &str, checked: bool) -> String {
        match (self.needs(), checked) {
            (true, true) => format!("{key}#{}", self.changed),
            (true, false) => format!("{key}#unchecked:{}", self.changed),
            (false, true) => key.into(),
            (false, false) => format!("{key}#new:{}", self.changed),
        }
    }
}

impl Ledger {
    #[cfg(any(unix, test))]
    pub fn background_request(
        &mut self,
        request: &str,
        session: &str,
        name: &str,
        project: &str,
        at: u64,
    ) {
        if self.background.contains_key(request) {
            return;
        }
        self.book.seq += 1;
        self.refresh = true;
        self.background.insert(
            request.into(),
            AttentionLine {
                id: request.into(),
                project_root: project.into(),
                subject: format!("background:{session}"),
                group: AttentionGroup::Needs,
                kind: Approval,
                version: self.book.seq,
                at,
                text: format!("{name} runs in the background and wants to work with other agents."),
                says: AttentionSource::Provider,
                clauses: vec![],
                target: AttentionTarget::BackgroundConsent {
                    request: request.into(),
                    name: name.into(),
                },
                tab_id: None,
                since_seen: 0,
                muted: false,
            },
        );
    }
    #[cfg(any(unix, test))]
    pub fn background_remove(&mut self, request: &str) {
        if self.background.remove(request).is_some() {
            self.book.seq += 1;
            self.refresh = true;
        }
    }

    /// A space can hold many projects, so the folder decides and the space is the fallback.
    pub fn project(&mut self, cwd: Option<&str>, space: &str) -> String {
        let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
            return space.into();
        };
        match self.roots.get(cwd) {
            Some(Some(root)) => return root.clone(),
            Some(None) => {}
            None => {
                self.unplaced.insert(cwd.into());
            }
        }
        if space.is_empty() { cwd } else { space }.into()
    }
    pub fn placed(&mut self, found: Vec<(String, Option<String>)>) {
        if self.roots.len() + found.len() > LIMIT {
            self.roots.clear();
        }
        self.roots.extend(found);
        for (tab, (cwd, space)) in self.places.clone() {
            let project = self.project(cwd.as_deref(), &space);
            self.refresh |= self.tabs.insert(tab, project.clone()) != Some(project);
        }
        let panes: Vec<_> = self
            .live
            .iter()
            .filter_map(|(key, a)| Some((key.clone(), a.cwd.clone()?, a.pane?.0)))
            .collect();
        for (key, cwd, tab) in panes {
            let space = self.places.get(&tab).map_or("", |p| &p.1).to_owned();
            let project = self.project(Some(&cwd), &space);
            let live = self.live.get_mut(&key).unwrap();
            if live.project == project {
                continue;
            }
            live.project = project.clone();
            self.refresh = true;
            if let Some(row) = self.book.rows.get_mut(&key) {
                row.project = project;
                self.dirty = true;
            }
        }
    }
    pub fn touch(&mut self, key: &str) {
        self.book.seq += 1;
        self.dirty = true;
        self.refresh = true;
        self.book.rows.get_mut(key).unwrap().changed = self.book.seq;
    }
    pub fn edit(&mut self, key: &str, project: &str, at: u64, f: impl FnOnce(&mut Row) -> bool) {
        let mut fresh = Row::default();
        let row = self.book.rows.get_mut(key).unwrap_or(&mut fresh);
        if !f(row) {
            return;
        }
        row.at = row.at.max(at);
        row.project = project.into();
        if row.changed == 0 {
            self.book.rows.insert(key.into(), fresh);
        }
        self.touch(key);
    }
    pub fn prune(&mut self, now: u64) {
        let before = self.book.rows.len();
        self.book
            .rows
            .retain(|_, r| r.needs() || !r.flags.is_empty() || now.saturating_sub(r.at) < MONTH);
        if self.book.rows.len() > LIMIT {
            let mut candidates: Vec<_> = self
                .book
                .rows
                .iter()
                .filter(|(_, r)| !r.needs() && r.flags.is_empty())
                .map(|(k, r)| (r.open(), r.at, k.clone()))
                .collect();
            candidates.sort_unstable();
            for (_, _, key) in candidates.into_iter().take(self.book.rows.len() - LIMIT) {
                self.book.rows.remove(&key);
            }
        }
        if before != self.book.rows.len() {
            self.dirty = true;
            self.refresh = true;
        }
    }
    pub fn seen(&mut self, id: String, version: u64) {
        // Seen is bounded by the displayed answer version even if another answer arrived.
        let key = id
            .rsplit_once("#new:")
            .filter(|(_, stamp)| stamp.parse::<u64>().is_ok())
            .map_or(id.as_str(), |(key, _)| key);
        let Some(row) = self.book.rows.get_mut(key) else {
            return;
        };
        if row.needs() || version <= row.seen || version > row.version {
            return;
        }
        row.seen = version;
        if version == row.version {
            row.workers.clear();
        }
        self.touch(key);
    }
    pub fn skip(&mut self, scope: AttentionScope, seq: u64, now: Instant) -> Option<u64> {
        if seq > self.book.seq {
            return None;
        }
        let mut changes = vec![];
        for (key, row) in &mut self.book.rows {
            if row.changed > seq || row.needs() || !row.new_answer() {
                continue;
            }
            if match &scope {
                AttentionScope::All => true,
                AttentionScope::Line { id } => {
                    let checked = self.live.get(key).is_some_and(|a| a.checked);
                    id == &row.line_id(key, checked)
                }
                AttentionScope::Project { project_root } => project_root == &row.project,
            } {
                changes.push(Skipped {
                    key: key.clone(),
                    seen: row.seen,
                    version: row.version,
                    workers: std::mem::take(&mut row.workers),
                });
                row.seen = row.version;
            }
        }
        if changes.is_empty() {
            return None;
        }
        for skip in &changes {
            self.touch(&skip.key);
        }
        let token = self.book.seq;
        self.undo
            .retain(|u| now.duration_since(u.at) < Duration::from_secs(10));
        if self.undo.len() >= LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(Undo {
            token,
            at: now,
            changes,
        });
        Some(token)
    }
    pub fn undo(&mut self, token: u64, now: Instant) -> Result<(), String> {
        let index = self
            .undo
            .iter()
            .position(|u| u.token == token)
            .ok_or("Unknown skip")?;
        let undo = self.undo.remove(index).unwrap();
        if now.duration_since(undo.at) >= Duration::from_secs(10) {
            return Err("Undo expired".into());
        }
        for Skipped {
            key,
            seen,
            version,
            mut workers,
        } in undo.changes
        {
            if let Some(row) = self.book.rows.get_mut(&key).filter(|r| r.seen == version) {
                row.seen = seen;
                workers.append(&mut row.workers);
                row.workers = workers;
                self.touch(&key);
            }
        }
        Ok(())
    }
    pub fn dismiss(&mut self, id: String) -> Result<(), String> {
        let (key, _) = id.rsplit_once('#').ok_or("Invalid dismissal")?;
        let checked = self.live.get(key).is_some_and(|a| a.checked);
        let row = self.book.rows.get_mut(key).ok_or("Unknown line")?;
        if !row.open() || id != row.line_id(key, checked) {
            return Err("Line changed".into());
        }
        if checked && row.waiting.is_some() {
            return Err("Prompt still active".into());
        }
        // Dismiss only the displayed reasons. A joined answer stays New until seen or skipped.
        if row.needs() {
            row.dismissed.append(&mut row.failures);
            row.waiting = None;
            row.prompt = None;
            if row.lead.is_none() {
                row.flags.clear();
            }
        } else {
            row.seen = row.version;
            row.workers.clear();
        }
        self.touch(key);
        Ok(())
    }
    pub fn mute(&mut self, key: String, muted: bool, now: u64) -> Result<(), String> {
        let project = self
            .live
            .get(&key)
            .map(|a| &a.project)
            .or_else(|| self.book.rows.get(&key).map(|r| &r.project))
            .ok_or("Unknown session")?
            .clone();
        self.edit(&key, &project, now, |r| {
            let changed = r.muted != muted;
            r.muted = muted;
            changed
        });
        Ok(())
    }
    #[cfg(any(target_os = "macos", test))]
    pub fn sleep(&mut self) {
        for a in self.live.values_mut() {
            a.checked = false;
        }
        for view in self.views.values_mut() {
            if !matches!(view.report, TerminalReport::Visible) {
                view.report = TerminalReport::Unknown;
            }
        }
        self.refresh = true;
    }
    pub fn snapshot(&self) -> Attention {
        let mut view = Attention {
            seq: self.book.seq,
            away_since: self.away,
            ..Default::default()
        };
        let mut quiet: BTreeSet<_> = self.tabs.values().cloned().collect();
        quiet.remove("");
        for (key, row) in &self.book.rows {
            if !row.open() {
                continue;
            }
            let live = self.live.get(key);
            if !live.is_some_and(|a| a.checked) {
                view.unchecked.push(key.clone());
            } else if row.needs() {
                view.needs_count += 1;
            }
            quiet.remove(&row.project);
            let mut line = row.line(key, live);
            if matches!(line.target, AttentionTarget::Prompt { .. }) {
                if let Some(worker) = self.views.get(key) {
                    line.tab_id = Some(worker.tab);
                }
            }
            view.lines.push(line);
        }
        for (key, a) in &self.live {
            if a.lead.is_some() || self.book.rows.get(key).is_some_and(Row::open) {
                continue;
            }
            if let Some(since) = a.working {
                quiet.remove(&a.project);
                if a.checked {
                    view.working.push(AttentionWorking {
                        key: key.clone(),
                        name: a.name.clone(),
                        since,
                    });
                } else {
                    view.unchecked.push(key.clone());
                }
            }
        }
        for line in self.background.values() {
            quiet.remove(&line.project_root);
            view.needs_count += 1;
            view.lines.push(line.clone());
        }
        view.lines.sort_by_key(|l| match l.group {
            AttentionGroup::Needs => (0, false, l.at),
            AttentionGroup::New => (1, !l.text.ends_with('?'), u64::MAX - l.at),
        });
        view.quiet = quiet.into_iter().collect();
        view
    }
}

impl Row {
    fn line(&self, key: &str, live: Option<&Live>) -> AttentionLine {
        let mut facts = vec![];
        let mut add = |kind, at, text: String| {
            facts.push(AttentionClause {
                kind,
                at,
                text,
                says: if matches!(kind, NeedsYou | Ready) {
                    AttentionSource::Agent
                } else {
                    AttentionSource::Provider
                },
            })
        };
        if let Some((kind, at)) = self.waiting {
            add(
                kind,
                at,
                self.prompt.clone().unwrap_or_else(|| {
                    if kind == Approval {
                        "Approval requested"
                    } else {
                        "Input requested"
                    }
                    .into()
                }),
            );
        }
        for (&kind, &at) in &self.failures {
            add(
                kind,
                at,
                match kind {
                    Lost => "Session lost",
                    Undelivered => "Message not delivered",
                    Orphan => "Worker result without a lead",
                    _ => "Session failed",
                }
                .into(),
            );
        }
        if self.lead.is_none() {
            for f in &self.flags {
                add(f.kind, f.at, f.text.clone());
            }
        }
        if self.new_answer() {
            add(
                Finished,
                self.answer_at,
                self.quote.clone().unwrap_or_default(),
            );
        }
        if let Some(at) = self.workers.values().max() {
            add(WorkersBack, *at, self.workers.len().to_string());
        }
        facts.sort_by_key(|f| (f.kind, f.at));
        let head = facts.remove(0);
        let needs = self.needs();
        AttentionLine {
            id: self.line_id(key, live.is_some_and(|a| a.checked)),
            project_root: self.project.clone(),
            subject: key.into(),
            group: if needs {
                AttentionGroup::Needs
            } else {
                AttentionGroup::New
            },
            kind: head.kind,
            version: if needs { self.changed } else { self.version },
            at: head.at,
            text: head.text,
            says: head.says,
            clauses: facts,
            target: live
                .filter(|a| a.checked)
                .map(|a| a.target.clone())
                .unwrap_or_else(|| AttentionTarget::Session { key: key.into() }),
            tab_id: live.filter(|a| a.checked).and_then(|a| match a.target {
                AttentionTarget::Pane { tab_id, .. } => Some(tab_id),
                _ => a.pane.map(|(tab, _)| tab),
            }),
            since_seen: self.version - self.seen,
            muted: self.muted,
        }
    }
}
