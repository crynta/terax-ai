use super::*;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use terax_control_protocol::hook::StatusReport;
use tokio::time::Instant;

const CONTENT_DELAY: Duration = Duration::from_secs(4);
/// How often Claude's own file is looked at while nothing else happens.
const FETCHED_EVERY: Duration = Duration::from_secs(120);
const CHECKOUTS: &str = "agents:checkouts";

#[derive(Default)]
struct Changes {
    project: bool,
    registry: bool,
    jobs: bool,
    codex: bool,
    files: BTreeSet<PathBuf>,
    wal: bool,
    watch_titles: bool,
    check_titles: bool,
    external: bool,
    due: Option<Instant>,
}

impl Changes {
    fn path(&mut self, path: PathBuf) -> bool {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let parent = |dir: &str| path.parent().is_some_and(|p| p.ends_with(dir));
        if name == "state_5.sqlite" || name == "state_5.sqlite-wal" || name.ends_with(".jsonl") {
            if name.ends_with(".jsonl") {
                if !path
                    .file_stem()
                    .and_then(|f| f.to_str())
                    .is_some_and(valid_thread_id)
                {
                    return false;
                }
                self.files.insert(path);
            } else {
                self.wal = true;
                if self.watch_titles {
                    self.check_titles = true;
                }
            }
            if self.due.is_some() {
                return self.check_titles;
            }
            self.due = Some(Instant::now() + CONTENT_DELAY);
        } else if parent("sessions") && name.ends_with(".json") {
            self.registry = true;
        } else if parent("jobs") || name == "jobs" {
            self.jobs = true;
        } else if parent("thread-writer-locks")
            || matches!(
                name,
                "app-server-control" | "app-server-control.sock" | "thread-writer-locks"
            )
        {
            self.codex = true;
        } else if matches!(name, "HEAD" | "projects" | "sessions" | "worktrees")
            || parent("projects")
            || parent("worktrees")
        {
            self.project = true;
        } else {
            return false;
        }
        true
    }

    fn only_titles(&self) -> bool {
        self.check_titles
            && !self.external
            && !self.codex
            && !self.registry
            && !self.jobs
            && !self.project
            && !self.wal
            && self.files.is_empty()
    }

    fn take_ready(&mut self) -> Self {
        let mut batch = std::mem::take(self);
        self.watch_titles = batch.watch_titles;
        if batch.due.is_some_and(|t| t > Instant::now()) {
            self.files = std::mem::take(&mut batch.files);
            self.wal = std::mem::take(&mut batch.wal);
            self.due = batch.due.take();
        }
        batch
    }
}

impl FoundSessions {
    // The topic is a flat entity map so a timestamp change sends one row.
    // The export and command contracts keep their ordered arrays.
    fn delta(&self, previous: &Self) -> Change {
        let first = previous.project_root.is_empty() || previous.project_root != self.project_root;
        let mut patch = terax_state::Entities::default();
        macro_rules! field {
            ($key:literal, $field:ident) => {
                if first || self.$field != previous.$field {
                    patch
                        .upsert
                        .insert($key.into(), serde_json::json!(&self.$field));
                }
            };
        }
        field!("projectRoot", project_root);
        field!("projects", projects);
        field!("panes", panes);
        field!("agentProjects", agent_projects);
        field!("searchRevision", search_revision);
        field!("scanning", scanning);
        field!("more", more);
        field!("chatsMore", chats_more);
        field!("limits", limits);
        let mut old = std::collections::HashMap::new();
        if !first {
            old.extend(previous.sessions.iter().map(|r| (r.key.as_str(), r)));
        }
        for row in &self.sessions {
            if old.remove(row.key.as_str()) != Some(row) {
                patch
                    .upsert
                    .insert(format!("row:{}", row.key), serde_json::json!(row));
            }
        }
        if first {
            return Change::Replace(serde_json::Value::Object(
                patch.upsert.into_iter().collect(),
            ));
        }
        patch
            .remove
            .extend(old.into_keys().map(|key| format!("row:{key}")));
        Change::Entities(patch)
    }

    fn cool(&mut self) {
        self.scanning = true;
        for pane in &mut self.panes {
            pane.title_match = None;
        }
        for row in &mut self.sessions {
            if row.presence != FoundPresence::Saved {
                row.presence = FoundPresence::Open;
                row.since = None;
            }
        }
    }
}
use tokio::sync::Notify;

#[derive(Default)]
struct View {
    visible: bool,
    started: bool,
    closing: bool,
    generation: u64,
    limit: usize,
    extra: BTreeMap<String, usize>,
    last: FoundSessions,
    index: Arc<search::Index>,
}

#[derive(Default)]
pub(crate) struct Discovery {
    view: Mutex<View>,
    dirty: Notify,
    changes: Mutex<Changes>,
    request: AtomicU64,
    reports: Mutex<status::Reports>,
}

impl Discovery {
    fn lock(&self) -> std::sync::MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Changes> {
        self.changes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reports(&self) -> std::sync::MutexGuard<'_, status::Reports> {
        self.reports.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Numbers from Claude's status line, already tied to their pane. Kept
    /// while nothing is shown, so they are there when the list opens.
    pub(crate) fn report(&self, pty_id: u32, report: &StatusReport) {
        let changed = self
            .reports()
            .record(pty_id, report, millis(SystemTime::now()));
        if changed {
            self.wake();
        }
    }

    /// Turning the limits off forgets them under the same lock, so an answer
    /// that comes later cannot bring them back.
    pub(super) fn answered(
        &self,
        report: &StatusReport,
        wanted: impl Fn() -> bool,
    ) -> Vec<FoundLimits> {
        let limits = {
            let mut reports = self.reports();
            if !wanted() {
                return vec![];
            }
            reports.answered(report, millis(SystemTime::now()))
        };
        self.wake();
        limits
    }

    pub(crate) fn open_reports(&self, dir: &Path) {
        let now = millis(SystemTime::now());
        self.reports().open(dir.join("usage-limits.json"), now);
    }

    pub(crate) fn forget_reports(&self) {
        self.reports().forget();
        self.wake();
    }

    /// Also reads what Claude fetched for itself, unless the limits are off.
    fn look(&self, limits: bool) -> bool {
        limits
            && fetched::file()
                .is_some_and(|file| self.reports().look(&file, millis(SystemTime::now())))
    }

    async fn wait(&self, codex: &mut codex::Codex, limits: bool) {
        let due = self.pending().due;
        let now = millis(SystemTime::now());
        let reset = [codex.next_reset(now), self.reports().next_reset(now)]
            .into_iter()
            .flatten()
            .min();
        tokio::select! {
            _=self.dirty.notified()=>{},
            _=codex.changed()=>{self.pending().codex=true;},
            _=async {if let Some(at)=due{tokio::time::sleep_until(at).await}},if due.is_some()=>return,
            _=async {
                loop {
                    tokio::time::sleep(FETCHED_EVERY).await;
                    if self.look(limits) {
                        break;
                    }
                }
            },if limits=>return,
            _=async {if let Some(wait)=reset{tokio::time::sleep(wait).await}},if reset.is_some()=>return,
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    pub(crate) fn wake(&self) {
        self.pending().external = true;
        self.dirty.notify_one();
    }

    pub(super) fn show(self: &Arc<Self>, app: &AppHandle) -> Result<(), String> {
        let mut view = self.lock();
        if view.visible {
            return Ok(());
        }
        if !view.started {
            let this = self.clone();
            let app = app.clone();
            let rt = runtime()?;
            std::thread::Builder::new()
                .name("session discovery".into())
                .spawn(move || rt.block_on(this.run(app)))
                .map_err(|_| UNAVAILABLE.to_owned())?;
            view.started = true;
        }
        view.visible = true;
        view.closing = false;
        view.limit = PAGE;
        view.generation += 1;
        self.wake();
        Ok(())
    }

    pub(crate) fn hide(&self, stream: &StateStream) {
        let mut view = self.lock();
        view.visible = false;
        self.clear_index(&mut view);
        view.generation += 1;
        if !view.last.project_root.is_empty() {
            let mut cooled = view.last.clone();
            cooled.cool();
            stream.publish_for("main", [(TOPIC, cooled.delta(&view.last))]);
            view.last = cooled;
        }
        self.wake();
    }

    pub(crate) fn close(&self) {
        let mut view = self.lock();
        view.visible = false;
        view.closing = true;
        self.clear_index(&mut view);
        view.last = FoundSessions::default();
        view.generation += 1;
        self.wake();
    }

    pub(super) fn more_for(&self, root: &str) {
        let mut view = self.lock();
        if view.visible
            && ((root.is_empty() && view.last.chats_more > 0)
                || view
                    .last
                    .projects
                    .iter()
                    .any(|p| p.root == root && p.more > 0))
        {
            let extra = view.extra.entry(root.into()).or_default();
            *extra = extra.saturating_add(PAGE);
            self.wake();
        }
    }

    pub(super) fn more(&self) {
        let mut view = self.lock();
        if view.visible && view.last.more > 0 {
            view.limit = view.limit.saturating_add(PAGE);
            self.wake();
        }
    }

    pub(super) async fn search(
        self: Arc<Self>,
        query: String,
    ) -> Result<search::FoundSearch, String> {
        let ticket = self.request.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        if query.trim().is_empty() {
            return Ok(search::FoundSearch::default());
        }
        if query.len() > 4096 {
            return Err(UNAVAILABLE.into());
        }
        tauri::async_runtime::spawn_blocking(move || {
            let index = {
                let view = self.lock();
                if !view.visible || view.closing {
                    return None;
                }
                view.index.clone()
            };
            index.find(&query, || self.request.load(Ordering::SeqCst) != ticket)
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| UNAVAILABLE.into())
    }

    fn clear_index(&self, view: &mut View) {
        self.request.fetch_add(1, Ordering::SeqCst);
        view.index = Arc::default();
    }

    pub(super) fn selected(&self, key: &str) -> Option<FoundSession> {
        let view = self.lock();
        if !view.visible {
            return None;
        }
        // An older search hit need not be on the visible page. current()
        // still checks live ownership, action and cwd before any operation.
        view.index
            .get(key)
            .or_else(|| view.last.sessions.iter().find(|r| r.key == key))
            .filter(|r| r.action != FoundAction::None)
            .cloned()
    }

    fn publish(
        &self,
        app: &AppHandle,
        generation: u64,
        mut snapshot: FoundSessions,
        index: search::Index,
    ) {
        let mut view = self.lock();
        if generation != view.generation {
            return;
        }
        snapshot.search_revision = view
            .last
            .search_revision
            .wrapping_add(u32::from(!index.same_terms(&view.index)));
        view.index = Arc::new(index);
        if view.last != snapshot {
            app.state::<StateStream>()
                .publish_for("main", [(TOPIC, snapshot.delta(&view.last))]);
            view.last = snapshot;
        }
    }

    fn forget(&self, stream: &StateStream) {
        let mut view = self.lock();
        view.last = FoundSessions::default();
        self.clear_index(&mut view);
        stream.forget_private_topic("main", TOPIC);
    }

    async fn run(self: Arc<Self>, app: AppHandle) {
        let stream = app.state::<StateStream>();
        let mut watches = Watches::default();
        let mut sources = Sources::default();
        let mut scan = Scan::default();
        let mut titles = codex::TitleIndex::default();
        let mut active = None;
        let mut project = None;
        loop {
            let (visible, generation, mut limit) = {
                let mut v = self.lock();
                if v.closing {
                    v.started = false;
                    return;
                }
                (v.visible, v.generation, v.limit)
            };
            let root = workspace_state::active_local_root(&app).unwrap_or_default();
            let on = enabled(&app);
            let limits = crate::modules::agent::status_line::chosen(&app);
            let changed_root = self.lock().last.project_root != root;
            if !on || changed_root || root.is_empty() {
                self.forget(&stream);
            }
            if !visible || root.is_empty() {
                if active.take().is_some() {
                    if !visible && on && !changed_root {
                        agent_state::update_window(&app, "main", |model| {
                            model.release_session_titles();
                            (Default::default(), ())
                        });
                    }
                    watches = Watches::default();
                    sources = Sources::default();
                    scan = Scan::default();
                    titles = codex::TitleIndex::default();
                    project = None;
                    stream.forget_private_topic("main", CHECKOUTS);
                    *self.pending() = Changes::default();
                }
                if !on || changed_root || root.is_empty() {
                    Scan::default().reconcile(&app, None);
                }
                self.dirty.notified().await;
                continue;
            }
            let mut batch = self.pending().take_ready();
            let identity = (generation, root.clone(), on);
            let switched = active.as_ref() != Some(&identity);
            if switched || batch.project {
                if switched {
                    if on {
                        let mut cached = self.lock().last.clone();
                        cached.project_root = root.clone();
                        cached.cool();
                        self.publish(&app, generation, cached, search::Index::default());
                    } else {
                        Scan::default().reconcile(&app, None);
                    }
                    self.lock().limit = PAGE;
                    self.lock().extra.clear();
                    limit = PAGE;
                }
                watches = Watches::default();
                titles = codex::TitleIndex::default();
                project = Project::new(Path::new(&root));
                scan = Scan::default();
                sources = Sources::default();
                active = Some(identity);
                if let Some(p) = &mut project {
                    stream.publish_for(
                        "main",
                        [(CHECKOUTS, Change::Replace(serde_json::json!(&p.checkouts)))],
                    );
                    if on {
                        scan = sources.scan(p, true).await;
                        scan.match_panes(&app);
                    }
                    watches.sync_project(&self, p);
                    #[cfg(target_os = "macos")]
                    if on {
                        let wal =
                            home("CODEX_HOME", ".codex").map(|d| d.join("state_5.sqlite-wal"));
                        watches.arm(&self, sources.claude.recent_files().into_iter().chain(wal));
                    }
                } else {
                    watches = Watches::default();
                    stream.forget_private_topic("main", CHECKOUTS);
                }
            } else if on {
                if let Some(p) = &project {
                    if batch.registry || batch.jobs {
                        if let Some(dir) = home("CLAUDE_CONFIG_DIR", ".claude") {
                            sources.claude.state(&dir, p, &mut scan, batch.jobs).await;
                            scan.match_panes(&app);
                        }
                    }
                    if batch.codex {
                        if let Some(dir) = home("CODEX_HOME", ".codex") {
                            sources.codex.scan(&dir, p, &mut scan).await;
                            scan.match_panes(&app);
                        }
                        batch.wal = false;
                    }
                    let dir = home("CODEX_HOME", ".codex");
                    watches.rearm(&self, &batch, dir.as_deref());
                    if batch.only_titles() && dir.as_deref().is_some_and(|d| titles.unchanged(d)) {
                        self.wait(&mut sources.codex, limits).await;
                        continue;
                    }
                    sources.content(p, &mut scan, batch, dir.as_deref());
                }
            }
            if generation != self.lock().generation
                || enabled(&app) != on
                || workspace_state::active_local_root(&app).as_ref() != Some(&root)
            {
                continue;
            }
            if on {
                let mut projection = scan.clone();
                if let Some(p) = &project {
                    p.resolve_missing(&mut projection);
                }
                projection.reconcile(&app, project.as_ref());
                // Recheck names on WAL changes independently of the slower
                // transcript and history refresh. Never cache a title join.
                self.pending().watch_titles = !projection.pane_titles.is_empty();
                titles = home("CODEX_HOME", ".codex")
                    .and_then(|dir| projection.display_titles(&dir).ok())
                    .unwrap_or_default();
                let index = search::Index::build(&projection);
                let extra = self.lock().extra.clone();
                let now = millis(SystemTime::now());
                let hidden = app
                    .state::<SettingsStore>()
                    .read_settings(|s| s.hidden_sessions.clone());
                let mut snapshot = projection.page(root, limit, &extra, &hidden, now);
                sources.codex.measure(&mut snapshot, now);
                self.look(limits);
                self.reports().apply(&mut snapshot, now);
                if let Some(p) = &project {
                    // New panes and incremental provider events can introduce
                    // a repository while the view stays open.
                    if watches.git_count != p.git_watch_count() {
                        watches.sync_project(&self, p);
                    }
                    for item in &mut snapshot.projects {
                        item.icon = p.icon(&app.state::<WorkspaceRegistry>(), &item.root);
                    }
                }
                self.publish(&app, generation, snapshot, index);
            }
            self.wait(&mut sources.codex, limits).await;
        }
    }
}

impl Sources {
    fn content(
        &mut self,
        project: &Project,
        scan: &mut Scan,
        batch: Changes,
        codex: Option<&Path>,
    ) {
        self.claude.content(project, scan, batch.files);
        if batch.wal {
            if let Some(dir) = codex {
                self.codex.content(dir, project, scan);
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "vnode.rs"]
mod vnode;

#[derive(Default)]
struct Watches {
    #[cfg(target_os = "macos")]
    streams: Option<vnode::Streams>,
    watcher: Option<RecommendedWatcher>,
    paths: BTreeSet<PathBuf>,
    git_count: usize,
}

impl Watches {
    fn sync_project(&mut self, discovery: &Arc<Discovery>, project: &Project) {
        self.sync(discovery, project.watch_paths());
        self.git_count = project.git_watch_count();
    }

    #[cfg(target_os = "macos")]
    fn arm(&mut self, signal: &Arc<Discovery>, paths: impl Iterator<Item = PathBuf>) {
        for path in paths {
            if self.streams.is_none() {
                self.streams = vnode::Streams::new(signal.clone());
            }
            if let Some(streams) = &mut self.streams {
                streams.arm(&path);
            }
        }
    }

    fn rearm(&mut self, signal: &Arc<Discovery>, batch: &Changes, dir: Option<&Path>) {
        #[cfg(target_os = "macos")]
        {
            let wal = dir
                .filter(|_| batch.wal || batch.check_titles)
                .map(|d| d.join("state_5.sqlite-wal"));
            self.arm(signal, batch.files.iter().cloned().chain(wal));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (signal, batch, dir);
    }

    fn sync(&mut self, discovery: &Arc<Discovery>, paths: BTreeSet<PathBuf>) {
        if self.watcher.is_none() {
            let signal = discovery.clone();
            self.watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
                let mut pending = signal.pending();
                match result {
                    Ok(event) if !matches!(event.kind, EventKind::Access(_)) => {
                        let mut wake = false;
                        for path in event.paths {
                            wake |= pending.path(path);
                        }
                        if wake {
                            signal.dirty.notify_one();
                        }
                    }
                    Err(_) => {
                        pending.project = true;
                        signal.dirty.notify_one();
                    }
                    _ => {}
                }
            })
            .ok();
        }
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        let paths: BTreeSet<_> = paths.into_iter().filter(|p| p.is_dir()).collect();
        for path in self.paths.difference(&paths) {
            let _ = watcher.unwatch(path);
        }
        let mut active = BTreeSet::new();
        for path in paths {
            if self.paths.contains(&path)
                || watcher.watch(&path, RecursiveMode::NonRecursive).is_ok()
            {
                active.insert(path);
            }
        }
        self.paths = active;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_and_removed_rows_reconstruct_the_same_snapshot_as_reconnecting() {
        let home = tempfile::tempdir().unwrap();
        let project = Project::new(home.path()).unwrap();
        let row = |n| {
            project
                .row(
                    "claude",
                    &format!("{n:08}-2222-4333-a444-555555555555"),
                    home.path().to_str().unwrap(),
                )
                .unwrap()
        };
        let first = FoundSessions {
            project_root: "fixture".into(),
            sessions: vec![row(1), row(2), row(3)],
            ..Default::default()
        };
        let mut next = first.clone();
        let removed = next.sessions.remove(0);
        next.sessions[0].name = Some("Renamed".into());
        next.sessions.push(row(4));
        next.search_revision += 1;
        let initial = |s: &FoundSessions| s.delta(&FoundSessions::default());
        let Change::Replace(mut wire) = initial(&first) else {
            panic!()
        };
        let Change::Entities(patch) = next.delta(&first) else {
            panic!()
        };
        assert_eq!(
            patch.remove,
            BTreeSet::from([format!("row:{}", removed.key)])
        );
        assert_eq!(patch.upsert.len(), 3);
        for key in patch.remove {
            wire.as_object_mut().unwrap().remove(&key);
        }
        wire.as_object_mut().unwrap().extend(patch.upsert);
        assert_eq!(Change::Replace(wire), initial(&next));
    }

    #[test]
    fn events_are_coalesced_and_hiding_revokes_selection() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(Discovery::default());
        let mut watches = Watches::default();
        let path = dir.path().canonicalize().unwrap();
        watches.sync(&source, BTreeSet::from([path.clone()]));
        fs::write(path.join("HEAD"), "ref: refs/heads/test").unwrap();
        runtime().unwrap().block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(5), source.dirty.notified())
                .await
                .unwrap();
        });
        watches.sync(&source, BTreeSet::new());
        assert!(watches.paths.is_empty());
        let project = Project::new(&path).unwrap();
        let mut row = project
            .row(
                "claude",
                "11111111-2222-4333-a444-555555555555",
                &crate::modules::fs::to_canon(&path),
            )
            .unwrap();
        row.presence = FoundPresence::Working;
        row.since = Some(1);
        row.action = FoundAction::Reveal;
        let key = row.key.clone();
        {
            let mut view = source.lock();
            view.visible = true;
            view.last.project_root = "fixture".to_owned();
            let mut scan = Scan::default();
            scan.rows.insert(key.clone(), row.clone());
            view.index = Arc::new(search::Index::build(&scan));
            drop(view);
            assert!(source.selected(&key).is_some());
            let mut view = source.lock();
            view.last.sessions.push(row);
            view.last.more = 1;
            view.limit = PAGE;
        }
        assert!(source.selected(&key).is_some());
        source.more();
        assert_eq!(source.lock().limit, PAGE * 2);
        let stream = StateStream::default();
        let hub = stream.test_hub();
        hub.open_window("main");
        hub.set_subscribed("main", TOPIC.into(), true).unwrap();
        source.hide(&stream);
        assert!(source.selected(&key).is_none());
        let last = source.lock().last.clone();
        assert_eq!(last.sessions.len(), 1);
        assert_eq!(last.sessions[0].presence, FoundPresence::Open);
        assert_eq!(last.sessions[0].since, None);
        assert!(last.scanning);
        let poll = || hub.begin_poll("main", 0).unwrap().timeout().unwrap();
        assert_eq!(poll().frames.len(), 1);
        source.forget(&stream);
        assert_eq!(
            poll().frames[0].change,
            Change::Replace(serde_json::Value::Null)
        );
    }

    #[test]
    fn title_collisions_wake_before_the_wal_content_window() {
        let mut changes = Changes {
            watch_titles: true,
            ..Default::default()
        };
        for _ in 0..2 {
            assert!(changes.path("state_5.sqlite-wal".into()));
            let batch = changes.take_ready();
            assert!(batch.only_titles());
        }
        changes.external = true;
        assert!(changes.path("state_5.sqlite-wal".into()));
        assert!(!changes.take_ready().only_titles());
        assert!(changes.wal);
    }

    #[test]
    fn registry_and_locks_do_not_force_pending_content() {
        let mut changes = Changes::default();
        let file = PathBuf::from("11111111-2222-4333-a444-555555555555.jsonl");
        assert!(changes.path(file.clone()));
        let due = changes.due;
        for _ in 0..100 {
            assert!(!changes.path(file.clone()));
            assert!(!changes.path("state_5.sqlite-wal".into()));
        }
        assert!(changes.path("sessions/1.json".into()));
        assert!(changes.path("thread-writer-locks/test.lock".into()));
        let fast = changes.take_ready();
        assert!(fast.registry && fast.codex);
        assert!(fast.files.is_empty() && !fast.wal && !fast.project);
        assert_eq!(changes.due, due);
        changes.due = Some(Instant::now());
        let slow = changes.take_ready();
        assert_eq!(slow.files, BTreeSet::from([file]));
        assert!(slow.wal && !slow.registry && !slow.codex && !slow.project);
    }
}

#[cfg(all(test, unix))]
#[path = "load.rs"]
mod load;
