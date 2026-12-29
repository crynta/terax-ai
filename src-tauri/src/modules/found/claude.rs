mod moves;
use super::*;
use project::{entries, small};
use serde::Deserialize;
use std::io::{Read, Seek, SeekFrom};
use std::time::SystemTime;

const WINDOW: u64 = 64 * 1024;
/// The tail stretches back this far to meet where the last read ended.
const REACH: u64 = 1024 * 1024;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    custom_title: Option<String>,
    ai_title: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    timestamp: Option<String>,
    entrypoint: Option<String>,
    subtype: Option<String>,
    /// Of `derived-from`: everything it was made from, its own source last.
    #[serde(deserialize_with = "sources")]
    sessions: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    id: String,
    via: String,
}

/// An odd shape here must not cost the rest of the record.
fn sources<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<Source>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

// Parsed apart from `Record`: an odd shape here must not cost the title.
#[derive(Deserialize)]
struct Answer {
    #[serde(default, rename = "isSidechain")]
    sidechain: bool,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

#[derive(Default, Clone)]
struct Transcript {
    answered: bool,
    incomplete: bool,
    /// The session this one was split from.
    source: Option<String>,
    /// The last writer was `claude -p`: a script, not a conversation.
    scripted: bool,
    custom: Option<String>,
    ai: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    first: Option<i64>,
    last: Option<i64>,
    model: Option<String>,
    /// `Some(None)`: compacted, so the earlier number is no longer true.
    context: Option<Option<FoundContext>>,
    /// End of the last complete line read.
    end: Option<u64>,
    /// The tail reaches the previous read, so what it did not say still holds.
    continues: bool,
}

#[derive(Clone)]
struct Cached {
    modified: SystemTime,
    len: u64,
    end: Option<u64>,
    source: Option<String>,
    row: FoundSession,
}

fn after_last_line(data: &[u8]) -> Option<u64> {
    data.iter().rposition(|b| *b == b'\n').map(|n| n as u64 + 1)
}

impl Transcript {
    fn read(path: &Path, len: u64, seen: Option<u64>) -> Option<Self> {
        let mut file = fs::File::open(path).ok()?;
        let mut data = Vec::new();
        let mut result = Self::default();
        let tail = seen
            .and_then(|seen| len.checked_sub(seen))
            .filter(|unread| *unread < REACH)
            .map_or(WINDOW, |unread| (unread + 1).max(WINDOW));
        // Keep lines crossing the midpoint intact when both windows cover
        // the file. Otherwise the unread middle may contain the only answer.
        if len <= WINDOW + tail {
            file.take(WINDOW + tail).read_to_end(&mut data).ok()?;
            result.consume(&data);
            result.end = after_last_line(&data);
        } else {
            result.incomplete = true;
            (&mut file).take(WINDOW).read_to_end(&mut data).ok()?;
            if let Some(end) = data.iter().rposition(|b| *b == b'\n') {
                result.consume(&data[..end]);
            }
            // The head of a long file is history, not the present numbers.
            result.model = None;
            result.context = None;
            file.seek(SeekFrom::Start(len - tail)).ok()?;
            data.clear();
            file.take(tail).read_to_end(&mut data).ok()?;
            if let Some(first) = data.iter().position(|b| *b == b'\n') {
                result.consume(&data[first + 1..]);
            }
            result.end = after_last_line(&data).map(|n| len - tail + n);
            result.continues = seen.is_some_and(|seen| len - tail < seen && seen <= len);
        }
        Some(result)
    }

    fn consume(&mut self, bytes: &[u8]) {
        for line in bytes.split(|b| *b == b'\n') {
            let Ok(r) = serde_json::from_slice::<Record>(line) else {
                continue;
            };
            match r.kind.as_str() {
                "assistant" => {
                    self.answered = true;
                    self.measure(line);
                }
                "system" if r.subtype.as_deref() == Some("compact_boundary") => {
                    self.context = Some(None);
                }
                "custom-title" => self.custom = r.custom_title,
                "ai-title" => self.ai = r.ai_title,
                "derived-from" => {
                    let own = r.sessions.into_iter().rfind(|s| s.via == "fork");
                    self.source = own.map(|s| s.id).or(self.source.take());
                }
                _ => {}
            }
            if let Some(entrypoint) = r.entrypoint {
                self.scripted = entrypoint == "sdk-cli";
            }
            if self.cwd.is_none() {
                self.cwd = r.cwd;
            }
            if r.git_branch.is_some() {
                self.branch = r.git_branch;
            }
            if let Some(time) = r
                .timestamp
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
            {
                self.first.get_or_insert(time.timestamp_millis());
                self.last = Some(time.timestamp_millis());
            }
        }
    }

    fn measure(&mut self, line: &[u8]) {
        let Ok(answer) = serde_json::from_slice::<Answer>(line) else {
            return;
        };
        let Some(message) = answer.message.filter(|_| !answer.sidechain) else {
            return;
        };
        // Claude writes its own notices as answers of a `<synthetic>` model.
        if message.model.as_deref() == Some("<synthetic>") {
            return;
        }
        let Some(usage) = message.usage else {
            return;
        };
        if let Some(model) = meter::label(message.model) {
            self.model = Some(model);
        }
        if let Some(input) = usage.input_tokens {
            let tokens = input
                .saturating_add(usage.cache_creation_input_tokens.unwrap_or_default())
                .saturating_add(usage.cache_read_input_tokens.unwrap_or_default());
            self.context = Some(Some(FoundContext::new(tokens, None)));
        }
    }
}

#[derive(Default, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
struct Live {
    session_id: String,
    cwd: String,
    pid: u32,
    proc_start: String,
    job_id: String,
    name: Option<String>,
    name_source: Option<String>,
    entrypoint: String,
    kind: String,
    status: String,
    state: String,
    status_updated_at: Option<i64>,
    started_at: i64,
    updated_at: i64,
    id: String,
}

impl Live {
    fn background(&self) -> bool {
        self.id.len() == 8
            && self.session_id.starts_with(&self.id)
            && self.kind == "background"
            && !matches!(
                self.state.as_str(),
                "stopped" | "completed" | "failed" | "archived"
            )
    }

    /// Claude lists a job it has put away without a process. It can be
    /// attached to again, but until then it is history like any other.
    fn at_rest(&self) -> bool {
        self.background()
            && self.pid == 0
            && self.status.is_empty()
            && matches!(self.state.as_str(), "blocked" | "done")
    }

    fn merge(&self, row: &mut FoundSession, verified: bool, background: bool) {
        row.branch.clone_from(&row.checkout_branch);
        row.place = match self.entrypoint.as_str() {
            "claude-desktop" => FoundPlace::ClaudeApp,
            _ if background => FoundPlace::Background,
            "cli" => FoundPlace::Terminal,
            _ => FoundPlace::Unknown,
        };
        // 'derived' is Claude's automatic fallback, not an explicit or AI title.
        if self.name_source.as_deref() != Some("derived") {
            if let Some(name) = row.title(self.name.as_deref()) {
                row.name = Some(name);
            }
        }
        row.started_at = self.started_at;
        row.last_active_at = row
            .last_active_at
            .max(self.updated_at)
            .max(self.started_at)
            .max(self.status_updated_at.unwrap_or_default());
        row.presence = if verified {
            match self.status.as_str() {
                "busy" | "working" => FoundPresence::Working,
                "waiting" | "needs_input" | "needs_permission" => FoundPresence::Waiting,
                "idle" => FoundPresence::Idle,
                _ => FoundPresence::Open,
            }
        } else {
            FoundPresence::Open
        };
        row.since = (row.presence != FoundPresence::Open)
            .then_some(self.status_updated_at)
            .flatten();
        row.action = match row.place {
            FoundPlace::Background => FoundAction::Attach,
            FoundPlace::ClaudeApp if cfg!(any(target_os = "macos", windows)) => FoundAction::Reveal,
            _ => FoundAction::None,
        };
        row.unavailable = (row.action == FoundAction::None).then_some(if verified {
            FoundUnavailable::InUseElsewhere
        } else {
            FoundUnavailable::NotVerified
        });
    }
}

async fn list() -> Option<Vec<Live>> {
    use std::process::Stdio;
    let binary = crate::modules::lsp::env::resolve_binary("claude")?;
    let mut cmd = std::process::Command::new(binary);
    crate::modules::proc::hide_console(&mut cmd);
    let mut cmd = tokio::process::Command::from(cmd);
    cmd.args(["agents", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .kill_on_drop(true);
    for key in std::env::vars_os().map(|(key, _)| key) {
        if key.to_string_lossy().starts_with("TERAX_") {
            cmd.env_remove(key);
        }
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

#[derive(Default)]
pub(super) struct Claude {
    moves: moves::Moves,
    transcripts: BTreeMap<PathBuf, Cached>,
    listed: Option<Vec<Live>>,
}

fn encoded(path: &Path) -> String {
    super::super::fs::to_canon(path)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

impl Claude {
    #[cfg(target_os = "macos")]
    pub fn recent_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<_> = self.transcripts.iter().collect();
        files.sort_by_key(|(_, record)| std::cmp::Reverse(record.modified));
        files.into_iter().take(32).map(|(p, _)| p.clone()).collect()
    }

    pub(super) fn saved(&mut self, base: &Path, project: &mut Project, scan: &mut Scan) {
        let dirs: Vec<_> = project.roots.iter().map(|r| (encoded(r), r)).collect();
        let mut retained = BTreeSet::new();
        for dir in entries(base) {
            let Some(name) = dir.file_name().and_then(|v| v.to_str()) else {
                continue;
            };
            let fallback = dirs
                .iter()
                .find(|(prefix, _)| name == prefix)
                .map(|(_, root)| *root);
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            project.watch.insert(dir.clone());
            for path in entries(&dir) {
                if let Some(row) = self.file(&path, project, fallback) {
                    retained.insert(path);
                    scan.rows.insert(row.key.clone(), row);
                }
            }
        }
        self.transcripts.retain(|p, _| retained.contains(p));
    }

    fn file(
        &mut self,
        path: &Path,
        project: &Project,
        fallback: Option<&PathBuf>,
    ) -> Option<FoundSession> {
        if path.extension()? != "jsonl" {
            return None;
        }
        let id = path.file_stem()?.to_str().filter(|v| valid_thread_id(v))?;
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() == 0 {
            return None;
        }
        let modified = meta.modified().ok()?;
        let old = self.transcripts.get(path);
        if let Some(hit) = old.filter(|c| c.modified == modified && c.len == meta.len()) {
            return Some(hit.row.clone());
        }
        let record = Transcript::read(path, meta.len(), old.and_then(|c| c.end))?;
        // A root is in the form of the system, which on Windows no agent writes.
        let cwd = match record.cwd {
            Some(cwd) => cwd,
            None => super::super::fs::to_canon(fallback?),
        };
        let mut row = old
            .filter(|c| c.row.cwd == cwd)
            .map(|c| c.row.clone())
            .or_else(|| project.candidate("claude", id, &cwd))?;
        row.name = row
            .title(record.custom.as_deref())
            .or_else(|| row.title(record.ai.as_deref()));
        row.recorded_branch(record.branch);
        // Neither is worth a line in the history unless someone named it.
        row.unanswered =
            (!record.answered && !record.incomplete) || (record.scripted && row.name.is_none());
        row.last_active_at = record.last.unwrap_or_else(|| millis(modified));
        row.started_at = record.first.unwrap_or(row.last_active_at);
        // From the cache, not the row: a row for an aliased folder is rebuilt.
        match old.filter(|_| record.continues) {
            Some(old) => row.measured_as(&old.row),
            None => (row.model, row.context) = (None, None),
        }
        if record.model.is_some() {
            row.model = record.model;
        }
        if let Some(context) = record.context {
            row.context = context;
        }
        let cached = Cached {
            modified,
            len: meta.len(),
            end: record.end,
            source: record.source,
            row: row.clone(),
        };
        self.transcripts.insert(path.into(), cached);
        Some(row)
    }

    // Content cannot assert liveness or replace a runtime's ownership decision.
    pub fn content(&mut self, project: &Project, scan: &mut Scan, paths: BTreeSet<PathBuf>) {
        for path in paths {
            let Some(dir) = path.parent().filter(|p| project.watch.contains(*p)) else {
                continue;
            };
            let fallback = project.roots.iter().find(|p| dir.ends_with(encoded(p)));
            if let Some(mut row) = self.file(&path, project, fallback) {
                for process in scan.live.get_mut(&row.key).into_iter().flatten() {
                    process.1.measured_as(&row);
                }
                if let Some(current) = scan.rows.get_mut(&row.key) {
                    current.measured_as(&row);
                    if row.name.is_some() || current.presence == FoundPresence::Saved {
                        current.name = row.name;
                    }
                    current.last_active_at = current.last_active_at.max(row.last_active_at);
                    if current.presence == FoundPresence::Saved {
                        current.branch = row.branch;
                        current.unanswered = row.unanswered;
                    }
                } else {
                    // A fresh file can race the PID registry. Only a state check grants resume.
                    row.block(FoundUnavailable::NotVerified);
                    scan.rows.insert(row.key.clone(), row);
                }
            } else if !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
            {
                if let Some(Cached { row, .. }) = self.transcripts.remove(&path) {
                    if scan
                        .rows
                        .get(&row.key)
                        .is_some_and(|r| r.presence == FoundPresence::Saved)
                    {
                        scan.rows.remove(&row.key);
                    }
                }
            }
        }
        self.moves.collapse(scan, &self.transcripts);
    }

    pub async fn scan(
        &mut self,
        home: &Path,
        project: &mut Project,
        scan: &mut Scan,
        refresh: bool,
    ) {
        let projects = home.join("projects");
        project.watch.extend([
            home.to_owned(),
            home.join("sessions"),
            home.join("jobs"),
            projects.clone(),
        ]);
        if !home.is_dir() {
            return;
        }
        self.saved(&projects, project, scan);
        #[cfg(test)]
        {
            scan.transcripts = scan.rows.len();
        }
        self.live(home, project, scan, refresh).await;
    }

    pub async fn state(&mut self, home: &Path, project: &Project, scan: &mut Scan, jobs: bool) {
        scan.rows.retain(|_, r| r.provider != "claude");
        scan.behind.clear();
        scan.live.retain(|key, _| !key.starts_with("claude:"));
        scan.owners.clear();
        scan.parents.clear();
        for Cached { row, .. } in self.transcripts.values() {
            scan.rows.insert(row.key.clone(), row.clone());
        }
        self.live(home, project, scan, jobs).await;
    }

    async fn live(&mut self, home: &Path, project: &Project, scan: &mut Scan, refresh: bool) {
        let sessions = home.join("sessions");
        let mut registry = Vec::new();
        let mut uncertain = false;
        for path in entries(&sessions).filter(|p| p.extension().is_some_and(|e| e == "json")) {
            match small(&path, 64 * 1024).and_then(|v| serde_json::from_slice::<Live>(&v).ok()) {
                Some(row) if row.pid > 0 && valid_thread_id(&row.session_id) => registry.push(row),
                _ => uncertain = true,
            }
        }
        if refresh || self.listed.is_none() {
            self.listed = list().await;
            self.moves = moves::Moves::read(home);
        }
        let listed = self.listed.as_deref().unwrap_or_default();
        #[cfg(test)]
        {
            scan.listed = listed
                .iter()
                .filter(|l| project.row("claude", &l.session_id, &l.cwd).is_some())
                .count();
        }
        let processes = process::identities(&registry.iter().map(|r| r.pid).collect::<Vec<_>>());
        for r in &registry {
            let Some(mut row) = project.row("claude", &r.session_id, &r.cwd) else {
                continue;
            };
            let verified = processes.get(&r.pid).filter(|p| p.matches(&r.proc_start));
            let job = listed
                .iter()
                .find(|l| l.session_id == r.session_id && l.background());
            if let Some(saved) = scan.rows.get(&row.key) {
                if saved.presence != FoundPresence::Saved && verified.is_none() {
                    continue;
                }
                row.name = saved.name.clone();
                row.last_active_at = saved.last_active_at;
                row.measured_as(saved);
            }
            if let Some(identity) = verified {
                scan.owners.insert(r.pid, row.key.clone());
                if identity.parent != 0 {
                    scan.parents
                        .entry(identity.parent)
                        .and_modify(|key| {
                            if *key != row.key {
                                key.clear();
                            }
                        })
                        .or_insert_with(|| row.key.clone());
                }
            } else if !listed.iter().any(|l| l.session_id == r.session_id) {
                continue;
            }
            r.merge(&mut row, verified.is_some(), job.is_some());
            #[cfg(target_os = "macos")]
            if row.place == FoundPlace::Terminal && verified.is_some() {
                row.terminal = terminal::App::parent(r.pid);
                if row.terminal.is_some() {
                    row.action = FoundAction::Reveal;
                    row.unavailable = None;
                }
            }
            if verified.is_some() {
                scan.live_row(r.pid, row);
            } else if !scan.live.contains_key(&row.key) {
                scan.rows.insert(row.key.clone(), row);
            }
        }
        for r in listed {
            if !r.background() && (!refresh || r.kind != "interactive") {
                continue;
            }
            let Some(mut row) = project.row("claude", &r.session_id, &r.cwd) else {
                continue;
            };
            if let Some(saved) = scan.rows.get(&row.key) {
                if saved.presence != FoundPresence::Saved {
                    continue;
                }
                row.name = saved.name.clone();
                row.last_active_at = saved.last_active_at;
                row.measured_as(saved);
            }
            r.merge(&mut row, false, r.background());
            if r.at_rest() {
                row.presence = FoundPresence::Saved;
            }
            scan.rows.insert(row.key.clone(), row);
        }
        // An open session can have moved to another checkout since its
        // transcript was written. Ownership applies across project boundaries.
        let claimed: BTreeSet<_> = registry
            .iter()
            .chain(listed.iter().filter(|r| !r.at_rest()))
            .map(|r| r.session_id.as_str())
            .collect();
        for row in scan
            .rows
            .values_mut()
            .filter(|r| r.provider == "claude" && r.presence == FoundPresence::Saved)
        {
            if uncertain || self.listed.is_none() || claimed.contains(row.session_id.as_str()) {
                row.block(FoundUnavailable::NotVerified);
            }
        }
        self.moves.collapse(scan, &self.transcripts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    const ID: &str = "11111111-2222-4333-a444-555555555555";

    #[test]
    fn bounded_sparse_transcript_skips_messages_nested_workers_and_torn_tail() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::new(dir.path()).unwrap();
        let folder = dir.path().join("projects").join(encoded(&project.roots[0]));
        fs::create_dir_all(folder.join("worker/subagents")).unwrap();
        let path = folder.join(format!("{ID}.jsonl"));
        let mut file = fs::File::create(&path).unwrap();
        writeln!(file,"{}",serde_json::json!({"cwd":dir.path(),"message":{"customTitle":"untrusted"},"timestamp":"2026-01-01T00:00:00Z"})).unwrap();
        file.seek(SeekFrom::Start(1024 * 1024)).unwrap();
        writeln!(
            file,
            "\n{}",
            serde_json::json!({"type":"custom-title","customTitle":"middle"})
        )
        .unwrap();
        file.seek(SeekFrom::Start(256 * 1024 * 1024)).unwrap();
        writeln!(file,"\n{}",serde_json::json!({"type":"ai-title","aiTitle":"Parser","gitBranch":"feature","timestamp":"2026-01-01T01:00:00Z"})).unwrap();
        write!(file, "{{\"type\":\"custom-title\",\"customTitle\":").unwrap();
        fs::write(folder.join("worker/subagents/child.jsonl"), "{}").unwrap();
        let mut scanner = Claude::default();
        let mut scan = Scan::default();
        scanner.saved(&dir.path().join("projects"), &mut project, &mut scan);
        assert_eq!(scan.rows.len(), 1);
        let row = scan.rows.values().next().unwrap();
        assert!(row.eligible(), "unread middle may contain the only answer");
        assert_eq!(row.name.as_deref(), Some("Parser"));
        assert_eq!(row.branch.as_deref(), Some("feature"));
        assert_eq!(row.last_active_at - row.started_at, 3600000);
        writeln!(file, "\"Custom\"}}").unwrap();
        scanner.saved(&dir.path().join("projects"), &mut project, &mut scan);
        assert_eq!(
            scan.rows.values().next().unwrap().name.as_deref(),
            Some("Custom")
        );
    }

    fn answer(model: &str, input: u64) -> serde_json::Value {
        serde_json::json!({"type":"assistant","message":{"model":model,"content":[],"usage":{"input_tokens":input}}})
    }

    struct Fixture {
        _temp: tempfile::TempDir,
        project: Project,
        projects: PathBuf,
        path: PathBuf,
        source: Claude,
        scan: Scan,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let mut project = Project::new(temp.path()).unwrap();
            let projects = temp.path().join("projects");
            let folder = projects.join(encoded(&project.roots[0]));
            fs::create_dir_all(&folder).unwrap();
            project.watch.insert(folder.clone());
            let path = folder.join(format!("{ID}.jsonl"));
            let cwd = serde_json::json!({"type":"user","cwd":temp.path()});
            fs::write(&path, format!("{cwd}\n")).unwrap();
            Self {
                _temp: temp,
                project,
                projects,
                path,
                source: Claude::default(),
                scan: Scan::default(),
            }
        }

        fn write(&self, text: &str) {
            fs::OpenOptions::new()
                .append(true)
                .open(&self.path)
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        }

        fn line(&self, value: serde_json::Value) {
            self.write(&format!("{value}\n"));
        }

        fn padding(&self, bytes: usize) {
            self.line(serde_json::json!({"type":"user","message":{"content":"a".repeat(bytes)}}));
        }

        fn read(&mut self) -> (Option<String>, Option<u64>) {
            if self.scan.rows.is_empty() {
                self.source
                    .saved(&self.projects, &mut self.project, &mut self.scan);
            } else {
                self.source
                    .content(&self.project, &mut self.scan, [self.path.clone()].into());
            }
            let row = self.scan.rows.values().next().unwrap();
            assert_eq!(row.effort, None);
            assert!(row.context.is_none_or(|c| c.window.is_none()));
            (row.model.clone(), row.context.map(|c| c.tokens))
        }
    }

    fn said(model: &str, tokens: u64) -> (Option<String>, Option<u64>) {
        (Some(model.into()), Some(tokens))
    }

    #[test]
    fn the_last_main_thread_answer_says_model_and_context() {
        let mut f = Fixture::new();
        assert_eq!(f.read(), (None, None));
        f.line(serde_json::json!({"type":"assistant","message":{"model":"first","usage":{
            "input_tokens":1000,"cache_creation_input_tokens":20000,"cache_read_input_tokens":40000}}}));
        assert_eq!(f.read(), said("first", 61_000));

        let mut sidechain = answer("helper", 5_000);
        sidechain["isSidechain"] = true.into();
        f.line(sidechain);
        f.line(answer("<synthetic>", 0));
        for odd in [
            serde_json::json!({"type":"assistant"}),
            serde_json::json!({"type":"assistant","message":"text"}),
            serde_json::json!({"type":"assistant","message":{"model":"no-usage"}}),
            serde_json::json!({"type":"assistant","message":{"usage":null}}),
            serde_json::json!({"type":"assistant","message":{"model":null,"usage":{}}}),
        ] {
            f.line(odd);
        }
        assert_eq!(f.read(), said("first", 61_000));

        f.line(answer("second", 90_400));
        assert_eq!(f.read(), said("second", 90_000));

        f.line(serde_json::json!({"type":"system","subtype":"compact_boundary"}));
        assert_eq!(f.read(), (Some("second".into()), None));
        f.line(serde_json::json!({"type":"user","isCompactSummary":true}));
        assert_eq!(f.read(), (Some("second".into()), None));
        f.line(answer("second", 12_000));
        assert_eq!(f.read(), said("second", 12_000));

        let next = answer("third", 30_000).to_string();
        f.write(&next[..40]);
        assert_eq!(f.read(), said("second", 12_000));
        f.write(&format!("{}\n", &next[40..]));
        assert_eq!(f.read(), said("third", 30_000));

        // A count that moved less than a meter shows leaves the row equal.
        let before = f.scan.rows.values().next().unwrap().context;
        f.line(answer("third", 30_400));
        f.read();
        assert_eq!(f.scan.rows.values().next().unwrap().context, before);

        // A live registry entry rebuilds the row and must not lose them.
        f.source.listed = Some(vec![Live {
            session_id: ID.into(),
            id: ID[..8].into(),
            kind: "background".into(),
            cwd: crate::modules::fs::to_canon(&f.project.roots[0]),
            ..Default::default()
        }]);
        let home = f.projects.parent().unwrap().to_owned();
        runtime()
            .unwrap()
            .block_on(f.source.state(&home, &f.project, &mut f.scan, false));
        let row = f.scan.rows.values().next().unwrap();
        assert_eq!(row.action, FoundAction::Attach);
        assert_eq!(row.model.as_deref(), Some("third"));
        assert_eq!(row.context, before);
    }

    #[test]
    fn a_background_job_without_a_process_is_history_and_can_be_attached() {
        let mut f = Fixture::new();
        f.line(answer("model", 1_000));
        f.read();
        let home = f.projects.parent().unwrap().to_owned();
        for (state, presence) in [
            ("blocked", FoundPresence::Saved),
            ("done", FoundPresence::Saved),
            ("working", FoundPresence::Open),
        ] {
            f.source.listed = Some(vec![Live {
                session_id: ID.into(),
                id: ID[..8].into(),
                kind: "background".into(),
                state: state.into(),
                cwd: crate::modules::fs::to_canon(&f.project.roots[0]),
                ..Default::default()
            }]);
            runtime()
                .unwrap()
                .block_on(f.source.state(&home, &f.project, &mut f.scan, false));
            let row = f.scan.rows.values().next().unwrap();
            assert_eq!(row.presence, presence, "{state}");
            assert_eq!(row.action, FoundAction::Attach, "{state}");
        }
    }

    #[test]
    fn a_long_transcript_keeps_only_numbers_that_are_still_known() {
        let mut f = Fixture::new();
        f.line(answer("old", 1_000));
        for _ in 0..3 {
            f.padding(60_000);
        }
        // The head of a long file is history.
        assert_eq!(f.read(), (None, None));

        f.line(answer("new", 2_000));
        assert_eq!(f.read(), said("new", 2_000));
        // Longer than the window, but the tail stretches to the last read.
        f.padding(300_000);
        assert_eq!(f.read(), said("new", 2_000));
        f.padding(10);
        assert_eq!(f.read(), said("new", 2_000));
        // More than is worth reading: what happened there is unknown.
        f.padding(2 * REACH as usize);
        assert_eq!(f.read(), (None, None));
        f.line(answer("new", 3_000));
        assert_eq!(f.read(), said("new", 3_000));

        // A line still being written, longer than the reach, stalls nothing.
        f.write(r#"{"type":"user","padding":""#);
        f.write(&"a".repeat(2 * REACH as usize));
        assert_eq!(f.read(), (None, None));
        f.write("\"}\n");
        f.line(answer("new", 4_000));
        assert_eq!(f.read(), said("new", 4_000));

        // A compaction stays one behind a huge summary.
        f.line(serde_json::json!({"type":"system","subtype":"compact_boundary"}));
        f.padding(200_000);
        assert_eq!(f.read(), (Some("new".into()), None));

        let mut fresh = Claude::default();
        f.line(answer("last", 5_000));
        let mut scan = Scan::default();
        fresh.saved(&f.projects, &mut f.project, &mut scan);
        let row = scan.rows.values().next().unwrap();
        assert_eq!(row.model.as_deref(), Some("last"));
        assert_eq!(row.context.map(|c| c.tokens), Some(5_000));
    }

    #[test]
    fn a_script_run_is_no_conversation_until_a_person_continues_or_names_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/today\n").unwrap();
        let mut project = Project::new(root).unwrap();
        let dir = root.join("projects").join(encoded(&project.roots[0]));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{ID}.jsonl"));
        let script = r#"{"type":"assistant","entrypoint":"sdk-cli"}"#;
        for (more, shown) in [
            ("", 0),
            (r#"{"type":"assistant","entrypoint":"cli"}"#, 1),
            (r#"{"type":"custom-title","customTitle":"Nightly"}"#, 1),
        ] {
            fs::write(&path, format!("{script}\n{more}\n")).unwrap();
            let mut source = Claude {
                listed: Some(vec![]),
                ..Default::default()
            };
            let mut scan = Scan::default();
            runtime()
                .unwrap()
                .block_on(source.scan(root, &mut project, &mut scan, false));
            let found = scan.snapshot(String::new(), PAGE, millis(SystemTime::now()));
            assert_eq!(found.sessions.len(), shown, "{more}");
        }
    }

    #[test]
    fn only_a_real_answer_makes_a_fully_read_transcript_resumable() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/today\n").unwrap();
        let mut project = Project::new(root).unwrap();
        let dir = root.join("projects").join(encoded(&project.roots[0]));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{ID}.jsonl"));
        let mut file = fs::File::create(&path).unwrap();
        writeln!(file,"{}",serde_json::json!({"type":"user","message":{"type":"assistant"},"padding":"a".repeat(70000)})).unwrap();
        let mut source = Claude {
            listed: Some(vec![]),
            ..Default::default()
        };
        let mut scan = Scan::default();
        let rt = runtime().unwrap();
        rt.block_on(source.scan(root, &mut project, &mut scan, false));
        let snapshot = |s: &Scan| {
            s.clone()
                .snapshot(String::new(), PAGE, millis(SystemTime::now()))
        };
        let empty = snapshot(&scan);
        assert_eq!((empty.sessions.len(), empty.more), (0, 0));

        source.listed = Some(vec![Live {
            session_id: ID.into(),
            id: ID[..8].into(),
            kind: "background".into(),
            cwd: root.to_string_lossy().into(),
            ..Default::default()
        }]);
        rt.block_on(source.state(root, &project, &mut scan, false));
        let live = snapshot(&scan);
        assert_eq!(live.sessions[0].action, FoundAction::Attach);
        assert_eq!(live.sessions[0].branch.as_deref(), Some("today"));
        source.listed = Some(vec![]);
        rt.block_on(source.state(root, &project, &mut scan, false));
        assert!(snapshot(&scan).sessions.is_empty());

        for branch in [None, Some("then"), Some("HEAD")] {
            writeln!(
                file,
                "{}",
                serde_json::json!({"type":"assistant","gitBranch":branch})
            )
            .unwrap();
            source.content(&project, &mut scan, [path.clone()].into());
            let saved = snapshot(&scan);
            assert_eq!(saved.sessions.len(), 1);
            assert_eq!(
                saved.sessions[0].branch.as_deref(),
                branch.filter(|b| *b != "HEAD")
            );
            assert_eq!(saved.sessions[0].action, FoundAction::Resume);
        }
        file.set_len(0).unwrap();
        source.content(&project, &mut scan, [path].into());
        assert!(snapshot(&scan).sessions.is_empty());
    }

    #[test]
    fn idle_in_claude_app_keeps_the_clock_without_opening_a_terax_tab() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::new(dir.path()).unwrap();
        let mut row = project
            .row("claude", ID, dir.path().to_str().unwrap())
            .unwrap();
        Live {
            entrypoint: "claude-desktop".into(),
            status: "idle".into(),
            status_updated_at: Some(42),
            ..Default::default()
        }
        .merge(&mut row, true, false);
        let mut scan = Scan::default();
        scan.rows.insert(row.key.clone(), row);
        let snapshot = scan.snapshot(String::new(), PAGE, 86_400_042);
        let row = &snapshot.sessions[0];
        assert_eq!(row.place, FoundPlace::ClaudeApp);
        assert_eq!(row.presence, FoundPresence::Idle);
        assert_eq!(row.since, Some(42));
        assert!(!snapshot.projects[0].open);
        assert!(snapshot.panes.is_empty());
    }

    #[test]
    fn background_and_transcript_merge_and_only_a_running_job_can_attach() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::new(dir.path()).unwrap();
        let mut scan = Scan::default();
        let mut row = project
            .row("claude", ID, dir.path().to_str().unwrap())
            .unwrap();
        row.name = Some("Named".into());
        scan.rows.insert(row.key.clone(), row);
        let mut live = Live {
            session_id: ID.into(),
            id: ID[..8].into(),
            kind: "background".into(),
            cwd: dir.path().to_string_lossy().into(),
            state: "stopped".into(),
            ..Default::default()
        };
        assert!(!live.background());
        live.state = "running".into();
        let mut source = Claude {
            listed: Some(vec![live]),
            ..Default::default()
        };
        runtime()
            .unwrap()
            .block_on(source.scan(dir.path(), &mut project, &mut scan, false));
        assert_eq!(scan.rows.len(), 1);
        let row = scan.rows.values().next().unwrap();
        assert_eq!(row.name.as_deref(), Some("Named"));
        assert_eq!(
            (row.presence, row.place, row.action),
            (
                FoundPresence::Open,
                FoundPlace::Background,
                FoundAction::Attach
            )
        );
    }

    #[test]
    fn stale_busy_cannot_work_or_resume_and_derived_cannot_override() {
        let temp = tempfile::tempdir().unwrap();
        let mut project = Project::new(temp.path()).unwrap();
        let mut scanner = Claude {
            listed: Some(vec![]),
            ..Default::default()
        };
        let registry = temp.path().join("sessions");
        fs::create_dir(&registry).unwrap();
        for pid in [u32::MAX, std::process::id()] {
            let record = serde_json::json!({"sessionId":ID,"cwd":temp.path(),"status":"busy","pid":pid,"procStart":"other","nameSource":"derived","name":"Folder suggestion"});
            fs::write(registry.join("1.json"), record.to_string()).unwrap();
            let mut scan = Scan::default();
            let mut row = project
                .row("claude", ID, temp.path().to_str().unwrap())
                .unwrap();
            row.name = Some("Named".into());
            scan.rows.insert(row.key.clone(), row);
            runtime()
                .unwrap()
                .block_on(scanner.scan(temp.path(), &mut project, &mut scan, false));
            let row = scan.rows.values().next().unwrap();
            assert_eq!(row.presence, FoundPresence::Saved);
            assert_eq!(row.action, FoundAction::None);
            assert_eq!(row.unavailable, Some(FoundUnavailable::NotVerified));
            assert_eq!(row.name.as_deref(), Some("Named"));
            let live: Live = serde_json::from_value(record).unwrap();
            let mut verified = row.clone();
            live.merge(&mut verified, true, false);
            assert_eq!(verified.presence, FoundPresence::Working);
            assert_eq!(verified.name, row.name);
        }
    }
    #[cfg(unix)]
    #[test]
    fn two_real_registry_processes_reduce_and_exit_without_losing_the_session() {
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let spawn = || {
            Child(
                std::process::Command::new("sleep")
                    .arg("30")
                    .spawn()
                    .unwrap(),
            )
        };
        let mut busy = spawn();
        let idle = spawn();
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("sessions")).unwrap();
        let project = Project::new(temp.path()).unwrap();
        let write = |name: &str, pid: u32, status: &str, since: i64| {
            let start = std::process::Command::new("/bin/ps")
                .env("LC_ALL", "C")
                .env("TZ", "UTC")
                .args(["-p", &pid.to_string(), "-o", "lstart="])
                .output()
                .unwrap();
            fs::write(temp.path().join("sessions").join(name), serde_json::json!({
                "sessionId": ID, "pid": pid, "procStart": String::from_utf8(start.stdout).unwrap().trim(),
                "cwd": temp.path(), "status": status, "statusUpdatedAt": since, "entrypoint": "cli"
            }).to_string()).unwrap();
        };
        let mut source = Claude {
            listed: Some(vec![]),
            ..Default::default()
        };
        let mut scan = Scan::default();
        let rt = runtime().unwrap();
        for (a, b) in [("a.json", "b.json"), ("b.json", "a.json")] {
            write(a, busy.0.id(), "busy", 10);
            write(b, idle.0.id(), "idle", 99);
            rt.block_on(source.state(temp.path(), &project, &mut scan, false));
            let row = scan.rows.values().next().unwrap();
            assert_eq!(scan.rows.len(), 1);
            assert_eq!(row.presence, FoundPresence::Working);
            assert_eq!(row.since, Some(10));
            assert_eq!(row.live_process_count, 2);
        }
        busy.0.kill().unwrap();
        busy.0.wait().unwrap();
        rt.block_on(source.state(temp.path(), &project, &mut scan, false));
        let row = scan.rows.values().next().unwrap();
        assert_eq!(row.presence, FoundPresence::Idle);
        assert_eq!(row.since, Some(99));
        assert_eq!(row.live_process_count, 1);
    }
}

// Unlike attach clients, the session registry identifies the actual worker.
// This grants no authority; it only avoids telling people to resume a live job.
pub(super) fn restart_sessions(home: &Path) -> Vec<(String, String, Option<String>, i64)> {
    let records: Vec<Live> = entries(&home.join("sessions"))
        .filter_map(|path| {
            let record: Live = serde_json::from_slice(&small(&path, 64 * 1024)?).ok()?;
            (record.kind == "bg"
                && record.pid > 0
                && valid_thread_id(&record.session_id)
                && record.job_id == record.session_id[..8]
                && path.file_stem()?.to_str()? == record.pid.to_string())
            .then_some(record)
        })
        .collect();
    let processes = process::identities(&records.iter().map(|r| r.pid).collect::<Vec<_>>());
    restart_rows(home, records, |r| {
        processes
            .get(&r.pid)
            .is_some_and(|p| p.matches(&r.proc_start))
    })
}

fn restart_rows(
    home: &Path,
    records: Vec<Live>,
    live: impl Fn(&Live) -> bool,
) -> Vec<(String, String, Option<String>, i64)> {
    let mut rows = BTreeMap::new();
    for r in records {
        if !live(&r) {
            continue;
        }
        let dir = home.join("jobs").join(&r.job_id);
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Some(job) = small(&dir.join("state.json"), 128 * 1024)
            .and_then(|b| serde_json::from_slice::<Live>(&b).ok())
        else {
            continue;
        };
        if job.session_id != r.session_id
            || matches!(
                job.state.as_str(),
                "stopped" | "completed" | "failed" | "archived"
            )
        {
            continue;
        }
        rows.insert(
            r.session_id.clone(),
            (r.session_id, r.cwd, job.name, r.started_at),
        );
    }
    rows.into_values().collect()
}

#[cfg(test)]
mod restart_tests {
    use super::*;
    #[test]
    fn background_restart_requires_a_live_worker_and_its_exact_job() {
        let home = tempfile::tempdir().unwrap();
        let id = "16916916-9169-4169-8169-169169169169";
        let dir = home.path().join("jobs/16916916");
        fs::create_dir_all(&dir).unwrap();
        let record = Live {
            session_id: id.into(),
            job_id: "16916916".into(),
            pid: 7,
            proc_start: "fixture-start".into(),
            kind: "bg".into(),
            cwd: "/fixture".into(),
            started_at: 10,
            ..Live::default()
        };
        let job = |id: &str, state: &str| {
            fs::write(
                dir.join("state.json"),
                serde_json::json!({"sessionId":id, "state":state, "name":"Synthetic job"})
                    .to_string(),
            )
            .unwrap()
        };
        job(id, "idle");
        let live = |r: &Live| r.pid == 7 && r.proc_start == "fixture-start";
        let rows = restart_rows(home.path(), vec![record.clone(), record.clone()], live);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, id);
        assert_eq!(rows[0].3, 10);
        let mut reused = record.clone();
        reused.proc_start = "different-start".into();
        assert!(restart_rows(home.path(), vec![reused], live).is_empty());
        assert!(restart_rows(home.path(), vec![record.clone()], |_| false).is_empty());
        job("26916916-9169-4169-8169-169169169169", "idle");
        assert!(restart_rows(home.path(), vec![record.clone()], live).is_empty());
        job(id, "stopped");
        assert!(restart_rows(home.path(), vec![record], live).is_empty());
    }
}
