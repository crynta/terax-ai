pub(super) mod rollout;

use super::*;
#[cfg(unix)]
use crate::modules::orchestration::codex::transport::{Connection, Endpoint};
use rusqlite::{Connection as Database, OpenFlags};

#[derive(Default)]
pub(super) struct Codex {
    #[cfg(unix)]
    connection: Option<Connection>,
    rollouts: rollout::Rollouts,
}

fn writer(home: &Path, id: &str) -> Option<bool> {
    let dir = home.join("thread-writer-locks");
    if !dir.is_dir() {
        return None;
    }
    match fs::File::open(dir.join(format!("{id}.lock"))) {
        Ok(file) => match file.try_lock_shared() {
            Ok(()) => Some(false),
            Err(fs::TryLockError::WouldBlock) => Some(true),
            Err(_) => None,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

fn classify(
    row: &mut FoundSession,
    lock: Option<bool>,
    status: &str,
    verified: bool,
    waiting: bool,
) {
    row.server_loaded = verified && matches!(status, "idle" | "active");
    row.presence = match status {
        "active" if verified && waiting => FoundPresence::Waiting,
        "active" if verified => FoundPresence::Working,
        "idle" => FoundPresence::Idle,
        "notLoaded" if lock != Some(true) => FoundPresence::Saved,
        _ => FoundPresence::Open,
    };
    if row.presence != FoundPresence::Saved {
        row.branch.clone_from(&row.checkout_branch);
    }
    row.action = match (row.presence, row.place) {
        // Idle is a loaded server thread, not an exclusive client lease.
        (FoundPresence::Idle, _) if verified => FoundAction::Resume,
        (FoundPresence::Saved, _) if lock == Some(false) => FoundAction::Resume,
        (FoundPresence::Saved, _) => FoundAction::None,
        (_, FoundPlace::CodexApp) => FoundAction::Reveal,
        _ => FoundAction::None,
    };
    row.unavailable = (row.action == FoundAction::None).then_some(
        if (verified && status == "active") || (status == "notLoaded" && lock == Some(true)) {
            FoundUnavailable::InUseElsewhere
        } else {
            FoundUnavailable::NotVerified
        },
    );
}

fn terminal_owner(row: &mut FoundSession, home: &Path) {
    #[cfg(target_os = "macos")]
    if row.presence == FoundPresence::Open {
        let path = home
            .join("thread-writer-locks")
            .join(format!("{}.lock", row.session_id));
        row.writer_pid = terminal::writer_pid(&path);
        row.live_process_count = u32::from(row.writer_pid.is_some());
        if row.place != FoundPlace::Terminal {
            return;
        }
        row.terminal = row.writer_pid.and_then(terminal::App::parent);
        if row.terminal.is_some() {
            row.action = FoundAction::Reveal;
            row.unavailable = None;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (row, home);
}

fn place(source: &str, origin: Option<&str>) -> FoundPlace {
    match (source, origin) {
        ("cli", _) | (_, Some("codex-tui")) => FoundPlace::Terminal,
        (_, Some("Codex Desktop" | "codex_work_desktop")) => FoundPlace::CodexApp,
        _ => FoundPlace::Unknown,
    }
}

// Use SQLite's normal read-only WAL view. immutable=1 can miss the latest
// archive or rename. Never select any prompt-derived column.
fn indexed(
    db: &Database,
    project: &Project,
    cached: &BTreeMap<String, FoundSession>,
) -> rusqlite::Result<BTreeMap<String, FoundSession>> {
    let mut statement = db.prepare(
        "SELECT id, cwd, name, git_branch, source, originator,
         coalesce(created_at_ms, created_at*1000),
         max(coalesce(recency_at_ms,0),coalesce(updated_at_ms, updated_at*1000)),
         rollout_path
         FROM threads WHERE archived=0 AND source IN ('cli','vscode')
         AND agent_path IS NULL AND agent_role IS NULL AND attached_thread_parent_id IS NULL
         AND (thread_source IS NULL OR thread_source IN ('user','realtime_voice'))",
    )?;
    let mut result = BTreeMap::new();
    let mut rows = statement.query([])?;
    while let Some(r) = rows.next()? {
        let id = r.get::<_, String>(0)?;
        let cwd = r.get::<_, String>(1)?;
        let Some(mut row) = cached
            .get(&format!("codex:{id}"))
            .filter(|row| row.cwd == cwd)
            .cloned()
            .or_else(|| project.candidate("codex", &id, &cwd))
        else {
            continue;
        };
        row.name = row.title(r.get::<_, Option<String>>(2)?.as_deref());
        row.recorded_branch(r.get(3)?);
        row.place = place(
            &r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?.as_deref(),
        );
        row.started_at = r.get(6)?;
        row.last_active_at = r.get(7)?;
        row.rollout = r.get::<_, Option<String>>(8)?.map(PathBuf::from);
        result.insert(row.key.clone(), row);
    }
    Ok(result)
}

#[cfg(unix)]
fn from_reply(
    project: &Project,
    v: &serde_json::Value,
    index: &BTreeMap<String, FoundSession>,
    verified: bool,
    home: &Path,
) -> Option<FoundSession> {
    let source = v["source"].as_str()?;
    if !matches!(source, "cli" | "vscode")
        || !v["parentThreadId"].is_null()
        || !v["attachedToThreadId"].is_null()
        || v["archived"] == true
    {
        return None;
    }
    let mut row = project.candidate("codex", v["id"].as_str()?, v["cwd"].as_str()?)?;
    row.name = row.title(v["name"].as_str());
    row.place = index
        .get(&row.key)
        .map(|r| r.place)
        .unwrap_or_else(|| place(source, v["originator"].as_str()));
    row.recorded_branch(v["gitInfo"]["branch"].as_str().map(str::to_owned));
    let homes = rollout::homes(home);
    row.rollout = v["path"]
        .as_str()
        .map(PathBuf::from)
        .filter(|p| rollout::owned(&homes, &row.session_id, p))
        .or_else(|| index.get(&row.key)?.rollout.clone());
    row.started_at = v["createdAt"].as_i64()?.checked_mul(1000)?;
    row.last_active_at = v["updatedAt"]
        .as_i64()?
        .max(v["recencyAt"].as_i64().unwrap_or_default())
        .checked_mul(1000)?;
    let status = &v["status"];
    let waiting = status["activeFlags"].as_array().is_some_and(|a| {
        a.iter()
            .any(|v| matches!(v.as_str(), Some("waitingOnApproval" | "waitingOnUserInput")))
    });
    let lock = writer(home, &row.session_id);
    classify(
        &mut row,
        lock,
        status["type"].as_str().unwrap_or_default(),
        verified,
        waiting,
    );
    if status["type"] == "notLoaded" && lock == Some(true) {
        terminal_owner(&mut row, home);
    }
    Some(row)
}

// Keep only the answers for names currently displayed by Codex panes.
// An unrelated WAL append need not rebuild the whole list.
type TitleMatches = BTreeMap<String, Option<(String, String)>>;

#[derive(Default)]
pub(super) struct TitleIndex {
    matches: TitleMatches,
    // Reuse only the read-only handle between WAL wakes. A fresh, short
    // transaction sees concurrent commits without holding a read lock at rest.
    #[cfg(unix)]
    reader: Option<(Database, (u64, u64))>,
}

#[cfg(unix)]
fn database_id(home: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let file = fs::metadata(home.join("state_5.sqlite")).ok()?;
    Some((file.dev(), file.ino()))
}

impl TitleIndex {
    fn read<'a>(home: &Path, names: impl Iterator<Item = &'a String>) -> rusqlite::Result<Self> {
        #[cfg(unix)]
        let id = database_id(home);
        let db = Database::open_with_flags(
            home.join("state_5.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(std::time::Duration::from_millis(15))?;
        let matches = Self::lookup(&db, names)?;
        #[cfg(unix)]
        if id.is_none() || id != database_id(home) {
            return Err(rusqlite::Error::InvalidPath(home.join("state_5.sqlite")));
        }
        Ok(Self {
            matches,
            #[cfg(unix)]
            reader: id.map(|id| (db, id)),
        })
    }

    fn lookup<'a>(
        db: &Database,
        names: impl Iterator<Item = &'a String>,
    ) -> rusqlite::Result<TitleMatches> {
        let tx = db.unchecked_transaction()?;
        let mut query = tx.prepare_cached(
            "SELECT id, cwd FROM threads WHERE archived=0 AND name=?1 COLLATE BINARY LIMIT 2",
        )?;
        let mut index = TitleMatches::new();
        for name in names {
            let mut rows = query.query([name])?;
            let unique = if let Some(first) = rows.next()? {
                let key = format!("codex:{}", first.get::<_, String>(0)?);
                let cwd = first.get::<_, String>(1)?;
                rows.next()?.is_none().then_some((key, cwd))
            } else {
                None
            };
            index.insert(name.clone(), unique);
        }
        Ok(index)
    }

    pub(super) fn unchanged(&self, home: &Path) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        #[cfg(unix)]
        {
            self.reader.as_ref().is_some_and(|(db, id)| {
                database_id(home) == Some(*id)
                    && Self::lookup(db, self.matches.keys()).is_ok_and(|next| next == self.matches)
                    && database_id(home) == Some(*id)
            })
        }
        #[cfg(not(unix))]
        Self::read(home, self.matches.keys()).is_ok_and(|next| next.matches == self.matches)
    }
}

impl Scan {
    // Only the disposable list projection calls this, after proven sessions
    // and workers have been removed. No title lookup in launch or routing.
    pub(super) fn display_titles(&mut self, home: &Path) -> rusqlite::Result<TitleIndex> {
        if self.pane_titles.is_empty() {
            return Ok(TitleIndex::default());
        }
        let names = self.pane_titles.values().collect::<BTreeSet<_>>();
        let index = TitleIndex::read(home, names.into_iter())?;
        let mut hidden = BTreeSet::new();
        for pane in &mut self.panes {
            let Some(name) = self.pane_titles.get(&pane.pty_id) else {
                continue;
            };
            let Some(Some((key, cwd))) = index.matches.get(name) else {
                continue;
            };
            let (also_in, row) = if let Some((pty, row)) = self.displayed.get(key) {
                (Some(*pty), row)
            } else if let Some(row) = self.rows.get(key) {
                (None, row)
            } else {
                continue;
            };
            if !row.server_loaded
                || row.name.as_ref() != Some(name)
                || row.cwd != super::super::fs::to_canon(cwd)
                || pane.key.is_some()
                || pane.project_root != row.project_root
            {
                continue;
            }
            pane.model.clone_from(&row.model);
            pane.effort.clone_from(&row.effort);
            pane.context = row.context;
            pane.rollout.clone_from(&row.rollout);
            pane.title_match = Some(FoundTitleMatch {
                also_in,
                key: key.clone(),
                name: name.clone(),
                started_at: row.started_at,
                last_active_at: row.last_active_at,
            });
            if let Some(root) = &row.project_root {
                FoundProject::touch(&mut self.projects, root, row.last_active_at, true);
            }
            hidden.insert(key);
        }
        for key in hidden {
            self.rows.remove(key);
        }
        Ok(index)
    }
}

impl Codex {
    #[cfg(unix)]
    async fn list(
        &mut self,
        project: &Project,
        index: &BTreeMap<String, FoundSession>,
        home: &Path,
    ) -> Option<Vec<FoundSession>> {
        use serde_json::json;
        if self.connection.is_none() {
            let (mut client, _) = Endpoint::UserDaemon.connect().await.ok()?;
            client.listing = true;
            self.connection = Some(client);
        }
        let client = self.connection.as_mut()?;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let process = || {
            client
                .peer()
                .and_then(|pid| process::identities(&[pid]).remove(&pid))
        };
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let before = process();
        let mut cursor = None::<String>;
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        loop {
            let reply = client
                .rpc(
                    "thread/list",
                    json!({
                        "cursor":cursor,"limit":100,"archived":false,"modelProviders":[],
                        "sourceKinds":["cli","vscode"],"useStateDbOnly":true
                    }),
                )
                .await
                .ok()?;
            for item in reply["data"].as_array()? {
                if let Some(row) = from_reply(project, item, index, true, home) {
                    result.push(row);
                }
            }
            cursor = reply["nextCursor"].as_str().map(str::to_owned);
            let Some(token) = &cursor else { break };
            if !seen.insert(token.clone()) {
                return None;
            }
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let verified = before.is_some()
            && before
                == client
                    .peer()
                    .and_then(|pid| process::identities(&[pid]).remove(&pid));
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let verified = false;
        if !verified {
            for r in &mut result {
                if r.server_loaded && r.place != FoundPlace::CodexApp {
                    r.block(FoundUnavailable::NotVerified);
                }
                r.server_loaded = false;
                if matches!(r.presence, FoundPresence::Working | FoundPresence::Waiting) {
                    r.presence = FoundPresence::Open;
                }
                if r.presence == FoundPresence::Idle && r.action == FoundAction::Resume {
                    r.action = if r.place == FoundPlace::CodexApp {
                        FoundAction::Reveal
                    } else {
                        FoundAction::None
                    };
                }
            }
        }
        Some(result)
    }

    fn index(
        home: &Path,
        project: &Project,
        scan: &Scan,
    ) -> rusqlite::Result<BTreeMap<String, FoundSession>> {
        Database::open_with_flags(
            home.join("state_5.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .and_then(|db| {
            db.busy_timeout(std::time::Duration::from_millis(15))?;
            indexed(&db, project, &scan.rows)
        })
        .map(|mut rows| {
            let homes = rollout::homes(home);
            for row in rows.values_mut() {
                row.rollout = row
                    .rollout
                    .take()
                    .filter(|p| rollout::owned(&homes, &row.session_id, p));
            }
            rows
        })
    }

    pub fn measure(&mut self, found: &mut FoundSessions, now: i64) {
        self.rollouts.measure(found, now);
    }

    pub fn next_reset(&self, now: i64) -> Option<std::time::Duration> {
        self.rollouts.next_reset(now)
    }

    pub fn content(&mut self, home: &Path, project: &Project, scan: &mut Scan) {
        let Ok(index) = Self::index(home, project, scan) else {
            return;
        };
        self.rollouts.recent(index.values());
        scan.rows.retain(|key, row| {
            row.provider != "codex"
                || index.contains_key(key)
                || row.presence != FoundPresence::Saved
        });
        for (key, mut row) in index {
            if let Some(current) = scan.rows.get_mut(&key) {
                current.name = row.name;
                current.last_active_at = row.last_active_at;
                current.rollout = row.rollout;
                if current.presence == FoundPresence::Saved {
                    current.branch = row.branch;
                }
            } else {
                let lock = writer(home, &row.session_id);
                classify(&mut row, lock, "notLoaded", false, false);
                scan.rows.insert(key, row);
            }
        }
    }

    pub async fn scan(&mut self, home: &Path, project: &Project, scan: &mut Scan) {
        scan.rows.retain(|_, r| r.provider != "codex");
        let index = Self::index(home, project, scan).unwrap_or_default();
        self.rollouts.recent(index.values());
        #[cfg(test)]
        {
            scan.indexed = index.len();
        }
        #[cfg(unix)]
        {
            if let Ok(Some(rows)) = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                self.list(project, &index, home),
            )
            .await
            {
                #[cfg(test)]
                {
                    scan.protocol = Some(rows.len());
                }
                for row in rows {
                    if scan
                        .rows
                        .get(&row.key)
                        .is_none_or(|old| presence_rank(row.presence) < presence_rank(old.presence))
                    {
                        scan.rows.insert(row.key.clone(), row);
                    }
                }
                return;
            }
            self.connection = None;
        }
        let unavailable = home
            .join("app-server-control/app-server-control.sock")
            .exists();
        for (key, mut row) in index {
            let lock = writer(home, &row.session_id);
            classify(&mut row, lock, "notLoaded", false, false);
            if lock == Some(true) {
                terminal_owner(&mut row, home);
            }
            if unavailable && row.action == FoundAction::Resume {
                row.block(FoundUnavailable::NotVerified);
            }
            scan.rows.insert(key, row);
        }
    }

    pub async fn changed(&mut self) {
        #[cfg(unix)]
        if let Some(client) = &mut self.connection {
            if client.events.is_empty() && client.read().await.is_err() {
                self.connection = None;
            } else {
                client.events.clear();
            }
            return;
        }
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "11111111-2222-4333-a444-555555555555";

    #[test]
    fn read_only_index_has_no_prompt_columns_and_rejects_noise() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/today").unwrap();
        let db_path = dir.path().join("fixture.sqlite");
        let db = Database::open(&db_path).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,cwd TEXT,name TEXT,git_branch TEXT,source TEXT,originator TEXT,
        created_at_ms INTEGER,created_at INTEGER,updated_at_ms INTEGER,updated_at INTEGER,recency_at_ms INTEGER,archived INTEGER,agent_path TEXT,agent_role TEXT,attached_thread_parent_id TEXT,thread_source TEXT);").unwrap();
        let cwd = dir.path().to_str().unwrap();
        db.execute("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1000)
        INSERT INTO threads SELECT printf('%08x-2222-4333-a444-555555555555',i),?1,NULL,NULL,'exec',NULL,0,0,0,0,0,0,NULL,NULL,NULL,'user' FROM n",[cwd]).unwrap();
        for (i, (source, archived, kind)) in [
            ("vscode", 1, "user"),
            ("subAgent", 0, "user"),
            ("vscode", 0, "guardian"),
            ("cli", 0, "user"),
        ]
        .iter()
        .enumerate()
        {
            let id = format!("{:08x}-2222-4333-a444-555555555555", i + 1001);
            db.execute("INSERT INTO threads VALUES(?1,?2,NULL,NULL,?3,NULL,NULL,1,4000,4,3000,?4,NULL,NULL,NULL,?5)",rusqlite::params![id,cwd,source,archived,kind]).unwrap();
        }
        let ro = Database::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        db.execute_batch("ALTER TABLE threads ADD rollout_path TEXT")
            .unwrap();
        let rows = indexed(&ro, &Project::new(dir.path()).unwrap(), &BTreeMap::new()).unwrap();
        assert_eq!(rows.len(), 1);
        let row = rows.values().next().unwrap();
        assert_eq!(row.name, None);
        assert_eq!(row.last_active_at, 4000);
        assert_eq!(row.branch, None);
        assert_eq!(row.place, FoundPlace::Terminal);
        let root = row.project_root.clone();
        let project = Project::new(dir.path()).unwrap();
        let mut cached = rows;
        for branch in [Some("then"), Some("HEAD"), None] {
            db.execute(
                "UPDATE threads SET git_branch=?1 WHERE source='cli'",
                [branch],
            )
            .unwrap();
            cached = indexed(&ro, &project, &cached).unwrap();
            assert_eq!(
                cached.values().next().unwrap().branch.as_deref(),
                branch.filter(|b| *b != "HEAD")
            );
        }
        // The application that recorded a session affects its source label only.
        db.execute(
            "UPDATE threads SET source='vscode',originator='Codex Desktop' WHERE source='cli'",
            [],
        )
        .unwrap();
        let mut scan = Scan {
            rows: indexed(&ro, &project, &cached).unwrap(),
            ..Scan::default()
        };
        project.classify(&mut scan);
        let desktop = scan.rows.values().next().unwrap();
        assert_eq!(desktop.place, FoundPlace::CodexApp);
        assert!(root.is_some());
        assert_eq!(desktop.project_root, root);
    }

    #[test]
    fn watch_only_skips_unchanged_global_matches() {
        let home = tempfile::tempdir().unwrap();
        let db = Database::open(home.path().join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT, cwd TEXT, name TEXT, archived INTEGER);
          INSERT INTO threads VALUES('1','/one','Task',0),('2','/two','task',0),('3','/three','Task',1);").unwrap();
        let name = "Task".to_string();
        let read = || TitleIndex::read(home.path(), std::iter::once(&name)).unwrap();
        let index = read();
        assert!(index.matches[&name].is_some());
        assert!(index.unchanged(home.path()));
        db.execute_batch("UPDATE threads SET archived=0 WHERE id='3'")
            .unwrap();
        assert!(!index.unchanged(home.path()));
        assert!(read().matches[&name].is_none());
        db.execute_batch("DELETE FROM threads WHERE id='3'")
            .unwrap();
        assert!(index.unchanged(home.path()));
        db.execute_batch("UPDATE threads SET name='Other' WHERE id='1'")
            .unwrap();
        assert!(!index.unchanged(home.path()));
        db.execute_batch("DROP TABLE threads").unwrap();
        assert!(!index.unchanged(home.path()));
    }

    #[cfg(unix)]
    #[test]
    fn replacing_the_database_invalidates_the_title_reader() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("state_5.sqlite");
        Database::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE threads(id TEXT, cwd TEXT, name TEXT, archived INTEGER)")
            .unwrap();
        let index = TitleIndex::read(home.path(), std::iter::once(&"Task".to_string())).unwrap();
        assert!(index.unchanged(home.path()));
        fs::rename(&path, home.path().join("old.sqlite")).unwrap();
        Database::open(&path).unwrap();
        assert!(!index.unchanged(home.path()));
    }

    #[test]
    fn only_a_verified_loaded_status_can_supply_display_metadata() {
        let home = tempfile::tempdir().unwrap();
        let mut row = Project::new(home.path())
            .unwrap()
            .row("codex", ID, home.path().to_str().unwrap())
            .unwrap();
        for (status, verified, loaded) in [
            ("active", true, true),
            ("idle", true, true),
            ("idle", false, false),
            ("active", false, false),
            ("notLoaded", true, false),
            ("unknown", true, false),
        ] {
            classify(&mut row, Some(true), status, verified, false);
            assert_eq!(row.server_loaded, loaded);
        }
    }

    #[test]
    fn writer_lock_and_unverified_activity_both_veto_resume() {
        let dir = tempfile::tempdir().unwrap();
        let locks = dir.path().join("thread-writer-locks");
        fs::create_dir(&locks).unwrap();
        let file = fs::File::create(locks.join(format!("{ID}.lock"))).unwrap();
        file.try_lock().unwrap();
        let mut row = Project::new(dir.path())
            .unwrap()
            .row("codex", ID, dir.path().to_str().unwrap())
            .unwrap();
        classify(&mut row, writer(dir.path(), ID), "notLoaded", false, false);
        assert_eq!(
            (row.presence, row.action),
            (FoundPresence::Open, FoundAction::None)
        );
        assert_eq!(row.unavailable, Some(FoundUnavailable::InUseElsewhere));
        drop(file);
        classify(&mut row, writer(dir.path(), ID), "notLoaded", false, false);
        assert_eq!(row.action, FoundAction::Resume);
        assert_eq!(row.unavailable, None);
        classify(&mut row, Some(false), "active", false, false);
        assert_eq!(row.unavailable, Some(FoundUnavailable::NotVerified));
        assert_eq!(
            (row.presence, row.action),
            (FoundPresence::Open, FoundAction::None)
        );
        classify(&mut row, Some(true), "idle", true, false);
        assert_eq!(
            (row.presence, row.action),
            (FoundPresence::Idle, FoundAction::Resume)
        );
        classify(&mut row, Some(true), "idle", false, false);
        assert_eq!(row.action, FoundAction::None);
        classify(&mut row, Some(true), "active", true, true);
        assert_eq!(row.presence, FoundPresence::Waiting);
    }

    #[cfg(unix)]
    #[test]
    fn list_omits_turns_and_only_live_rows_use_current_checkout() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/today").unwrap();
        let project = Project::new(dir.path()).unwrap();
        let mut v = serde_json::json!({"id":ID,"source":"cli","cwd":dir.path(),"createdAt":10,"updatedAt":20,"status":{"type":"notLoaded"},"turns":[]});
        let read = |v: &_| from_reply(&project, v, &BTreeMap::new(), true, dir.path()).unwrap();
        assert_eq!(read(&v).branch, None);
        v["gitInfo"] = serde_json::json!({"branch":"HEAD"});
        let saved = read(&v);
        assert_eq!(saved.branch, None);
        // thread/list does not populate turns, even on answered threads.
        assert!(saved.eligible());
        v["gitInfo"]["branch"] = "then".into();
        assert_eq!(read(&v).branch.as_deref(), Some("then"));
        v["status"]["type"] = "active".into();
        assert_eq!(read(&v).branch.as_deref(), Some("today"));
    }

    #[cfg(unix)]
    #[test]
    fn protocol_uses_only_name_and_requires_an_interactive_root() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::new(dir.path()).unwrap();
        let mut v = serde_json::json!({"id":ID,"source":"vscode","cwd":dir.path(),"createdAt":10,"updatedAt":20,"status":{"type":"active"},"name":null,"preview":"private","title":"private","first_user_message":"private"});
        let read = |v: &_| from_reply(&project, v, &BTreeMap::new(), true, dir.path());
        let row = read(&v).unwrap();
        assert_eq!(row.name, None);
        assert!(!serde_json::to_string(&row).unwrap().contains("private\""));
        assert_eq!(row.presence, FoundPresence::Working);
        v["parentThreadId"] = ID.into();
        assert!(read(&v).is_none());
        v["parentThreadId"] = serde_json::Value::Null;
        v["source"] = "exec".into();
        assert!(read(&v).is_none());
    }
}
