//! The numbers of a Codex rollout. The files only grow, so a change costs a
//! read of what was appended; the first read takes a bounded tail.
use super::super::*;
use serde::Deserialize;
use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

const FIRST: u64 = 256 * 1024;
/// More unread than this is not worth reading: start again from the tail.
const REACH: u64 = 1024 * 1024;
/// Also read for limits, whether or not the list shows them.
const RECENT: usize = 8;
const MAIN_LIMIT: &str = "codex";

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: Option<String>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    info: Option<Info>,
    rate_limits: Option<RateLimits>,
}

#[derive(Deserialize)]
struct Info {
    last_token_usage: Option<Usage>,
    model_context_window: Option<u64>,
}

#[derive(Deserialize)]
struct Usage {
    total_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct RateLimits {
    limit_id: Option<String>,
    primary: Option<Window>,
    secondary: Option<Window>,
}

#[derive(Deserialize)]
struct Window {
    used_percent: Option<f64>,
    window_minutes: Option<u64>,
    resets_at: Option<i64>,
}

#[derive(Default)]
struct Rollout {
    stamp: Option<(SystemTime, u64)>,
    /// End of the last complete line read.
    end: Option<u64>,
    model: Option<String>,
    effort: Option<String>,
    context: Option<FoundContext>,
}

struct Snapshot {
    at: i64,
    windows: Vec<FoundWindow>,
}

/// By limit id. Limits are the account's, so every session feeds one map.
type Limits = BTreeMap<String, Snapshot>;

impl Rollout {
    fn read(&mut self, path: &Path, limits: &mut Limits) -> Option<()> {
        let meta = path.symlink_metadata().ok().filter(|m| m.is_file())?;
        let len = meta.len();
        let stamp = (meta.modified().ok()?, len);
        if self.stamp == Some(stamp) {
            return Some(());
        }
        let mut file = fs::File::open(path).ok()?;
        let resume = self.end.filter(|end| *end <= len && len - end <= REACH);
        if resume.is_none() {
            *self = Self::default();
        }
        let start = resume.unwrap_or_else(|| len.saturating_sub(FIRST));
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut data = Vec::new();
        file.take(len - start).read_to_end(&mut data).ok()?;
        let skip = if resume.is_none() && start > 0 {
            data.iter()
                .position(|b| *b == b'\n')
                .map_or(data.len(), |n| n + 1)
        } else {
            0
        };
        // A torn last line stays unread until its newline arrives.
        if let Some(last) = data[skip..].iter().rposition(|b| *b == b'\n') {
            for line in data[skip..skip + last].split(|b| *b == b'\n') {
                self.consume(line, limits);
            }
            self.end = Some(start + (skip + last + 1) as u64);
        }
        self.stamp = Some(stamp);
        Some(())
    }

    fn consume(&mut self, line: &[u8], limits: &mut Limits) {
        let Ok(line) = serde_json::from_slice::<Line>(line) else {
            return;
        };
        if line.kind == "compacted" {
            self.context = None;
            return;
        }
        let Some(payload) = line.payload else {
            return;
        };
        if line.kind == "turn_context" {
            self.model = meter::label(payload.model);
            self.effort = meter::label(payload.effort);
        } else if line.kind == "event_msg" && payload.kind.as_deref() == Some("token_count") {
            if let Some(info) = payload.info {
                if let Some(tokens) = info.last_token_usage.and_then(|u| u.total_tokens) {
                    self.context = Some(FoundContext::new(tokens, info.model_context_window));
                }
            }
            let at = line
                .timestamp
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok());
            if let Some((rate, at)) = payload.rate_limits.zip(at) {
                record(limits, rate, at.timestamp_millis());
            }
        }
    }
}

fn record(limits: &mut Limits, rate: RateLimits, at: i64) {
    let id = meter::label(rate.limit_id).unwrap_or_else(|| MAIN_LIMIT.into());
    let windows: Vec<_> = [rate.primary, rate.secondary]
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(FoundWindow {
                minutes: w.window_minutes?,
                used_percent: w.used_percent.filter(|p| p.is_finite())?.round(),
                resets_at: w.resets_at.and_then(|s| s.checked_mul(1000)),
            })
        })
        .collect();
    if !windows.is_empty() && limits.get(&id).is_none_or(|old| at >= old.at) {
        limits.insert(id, Snapshot { at, windows });
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    rate_limits: Option<AnswerLimit>,
    rate_limits_by_limit_id: Option<BTreeMap<String, Option<AnswerLimit>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnswerLimit {
    limit_id: Option<String>,
    primary: Option<AnswerWindow>,
    secondary: Option<AnswerWindow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnswerWindow {
    used_percent: Option<f64>,
    window_duration_mins: Option<u64>,
    resets_at: Option<i64>,
}

/// The same limits as Codex's service answers them, where only the names differ.
pub(in crate::modules::found) fn answered(
    result: &serde_json::Value,
    now: i64,
) -> Option<Vec<FoundLimits>> {
    let answer = Answer::deserialize(result).ok()?;
    let window = |window: AnswerWindow| Window {
        used_percent: window.used_percent,
        window_minutes: window.window_duration_mins,
        resets_at: window.resets_at,
    };
    let mut limits = Limits::new();
    let named = answer.rate_limits_by_limit_id.unwrap_or_default();
    let named = crate::modules::codex_limits::identify(named, |v| &mut v.limit_id, meter::label);
    for limit in answer
        .rate_limits
        .into_iter()
        .chain(named.into_values().flatten())
    {
        let rate = RateLimits {
            limit_id: limit.limit_id,
            primary: limit.primary.map(window),
            secondary: limit.secondary.map(window),
        };
        record(&mut limits, rate, now);
    }
    let mut result: Vec<_> = limits
        .into_iter()
        .map(|(id, snapshot)| FoundLimits {
            provider: "codex".into(),
            id,
            at: snapshot.at,
            windows: snapshot.windows,
        })
        .collect();
    result.sort_by_key(|limit| limit.id != MAIN_LIMIT);
    Some(result)
}

/// The path comes from Codex's database or daemon. Only this session's own
/// rollout inside the Codex home is ever opened.
pub(super) fn owned(homes: &[PathBuf], id: &str, path: &Path) -> bool {
    let canon = PathBuf::from(crate::modules::fs::to_canon(path));
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&format!("{id}.jsonl")))
        && !path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        && homes.iter().any(|home| canon.starts_with(home))
}

pub(super) fn homes(home: &Path) -> Vec<PathBuf> {
    [Some(home.to_owned()), home.canonicalize().ok()]
        .into_iter()
        .flatten()
        .map(|p| PathBuf::from(crate::modules::fs::to_canon(p)))
        .collect()
}

#[derive(Default)]
pub(super) struct Rollouts {
    files: BTreeMap<PathBuf, Rollout>,
    limits: Limits,
    recent: Vec<PathBuf>,
    /// When the first published window stops being true.
    reset: Option<i64>,
}

impl Rollouts {
    pub fn recent<'a>(&mut self, rows: impl Iterator<Item = &'a FoundSession>) {
        let mut newest: Vec<_> = rows
            .filter_map(|r| Some((r.last_active_at, r.rollout.as_ref()?)))
            .collect();
        newest.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        self.recent = newest
            .into_iter()
            .take(RECENT)
            .map(|(_, path)| path.clone())
            .collect();
    }

    fn read(&mut self, path: &Path) -> Option<&Rollout> {
        let file = self.files.entry(path.to_owned()).or_default();
        file.read(path, &mut self.limits)?;
        Some(file)
    }

    /// Only what the snapshot shows is read, and only that stays cached.
    pub fn measure(&mut self, found: &mut FoundSessions, now: i64) {
        let mut shown = BTreeSet::new();
        for path in self.recent.clone() {
            self.read(&path);
            shown.insert(path);
        }
        for row in &mut found.sessions {
            let Some(path) = &row.rollout else { continue };
            shown.insert(path.clone());
            if let Some(file) = self.read(path) {
                row.model.clone_from(&file.model);
                row.effort.clone_from(&file.effort);
                row.context = file.context;
            }
        }
        for pane in &mut found.panes {
            let Some(path) = &pane.rollout else { continue };
            shown.insert(path.clone());
            if let Some(file) = self.read(path) {
                pane.model.clone_from(&file.model);
                pane.effort.clone_from(&file.effort);
                pane.context = file.context;
            }
        }
        self.files.retain(|path, _| shown.contains(path));
        found.limits = self.limits(now);
    }

    fn limits(&mut self, now: i64) -> Vec<FoundLimits> {
        self.reset = None;
        let mut result = Vec::new();
        for (id, snapshot) in &self.limits {
            let mut windows = Vec::new();
            for window in &snapshot.windows {
                let until = window.expires(snapshot.at);
                if until > now {
                    self.reset = Some(self.reset.map_or(until, |t| t.min(until)));
                }
                windows.extend(window.known(snapshot.at, now));
            }
            if !windows.is_empty() {
                result.push(FoundLimits {
                    provider: "codex".into(),
                    id: id.clone(),
                    at: snapshot.at - snapshot.at.rem_euclid(60_000),
                    windows,
                });
            }
        }
        result.sort_by_key(|l| l.id != MAIN_LIMIT);
        result
    }

    /// How long until the published limits need another look. Idle files wake
    /// nobody, and a passed window must not stay on screen.
    pub fn next_reset(&self, now: i64) -> Option<Duration> {
        let wait = self.reset?.saturating_sub(now).max(0);
        Some(Duration::from_millis(wait as u64) + Duration::from_secs(1))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Codex;
    use super::*;
    use serde_json::{json, Value};
    use std::io::Write;

    const ID: &str = "11111111-2222-4333-a444-555555555555";
    // 2026-01-01T00:00:00Z
    const T: i64 = 1_767_225_600_000;

    fn append(path: &Path, text: &str) {
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn line(path: &Path, value: Value) {
        append(path, &format!("{value}\n"));
    }

    fn turn(model: &str, effort: Value) -> Value {
        json!({"type":"turn_context","payload":{"model":model,"effort":effort,"cwd":"/fixture"}})
    }

    fn tokens(at: &str, total: u64, rate: Value) -> Value {
        json!({"timestamp":at,"type":"event_msg","payload":{"type":"token_count",
            "info":{"last_token_usage":{"total_tokens":total},"model_context_window":272000},
            "rate_limits":rate}})
    }

    fn window(percent: f64, minutes: u64, resets_at: i64) -> Value {
        json!({"used_percent":percent,"window_minutes":minutes,"resets_at":resets_at})
    }

    type Said = (Option<String>, Option<String>, Option<u64>);

    fn read(file: &mut Rollout, path: &Path) -> Said {
        file.read(path, &mut Limits::new()).unwrap();
        (
            file.model.clone(),
            file.effort.clone(),
            file.context.map(|c| c.tokens),
        )
    }

    fn said(model: &str, effort: Option<&str>, tokens: Option<u64>) -> Said {
        (Some(model.into()), effort.map(Into::into), tokens)
    }

    #[test]
    fn turns_and_token_counts_say_model_effort_and_context() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let mut file = Rollout::default();
        line(&path, json!({"type":"session_meta","payload":{"id":ID}}));
        assert_eq!(read(&mut file, &path), (None, None, None));
        line(&path, turn("first", "high".into()));
        line(&path, tokens("2026-01-01T00:00:00Z", 41_700, Value::Null));
        assert_eq!(
            read(&mut file, &path),
            said("first", Some("high"), Some(42_000))
        );
        assert_eq!(file.context.unwrap().window, Some(272_000));

        line(&path, turn("second", Value::Null));
        assert_eq!(read(&mut file, &path), said("second", None, Some(42_000)));

        for odd in [
            json!({"type":"event_msg","payload":{"type":"token_count"}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":null}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":{}}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{}}}}),
            json!({"type":"event_msg","payload":null}),
            json!({"type":"event_msg"}),
            json!({"type":"response_item","payload":{"type":"message","model":"not-this"}}),
        ] {
            line(&path, odd);
        }
        append(&path, "not json\n\n");
        assert_eq!(read(&mut file, &path), said("second", None, Some(42_000)));

        line(&path, json!({"type":"compacted","payload":{"message":""}}));
        assert_eq!(read(&mut file, &path), said("second", None, None));
        line(&path, tokens("2026-01-01T00:01:00Z", 9_000, Value::Null));
        assert_eq!(read(&mut file, &path), said("second", None, Some(9_000)));

        let next = turn("third", "low".into()).to_string();
        append(&path, &next[..30]);
        assert_eq!(read(&mut file, &path), said("second", None, Some(9_000)));
        append(&path, &format!("{}\n", &next[30..]));
        assert_eq!(
            read(&mut file, &path),
            said("third", Some("low"), Some(9_000))
        );

        fs::write(&path, format!("{}\n", turn("rewritten", Value::Null))).unwrap();
        assert_eq!(read(&mut file, &path), said("rewritten", None, None));
    }

    #[test]
    fn huge_lines_cost_one_bounded_read_and_never_stall() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let huge = |bytes: u64| {
            line(
                &path,
                json!({"type":"response_item","payload":{"output":"a".repeat(bytes as usize)}}),
            )
        };
        let count = |total| tokens("2026-01-01T00:00:00Z", total, Value::Null);
        let mut file = Rollout::default();
        line(&path, turn("first", "high".into()));
        line(&path, count(1_000));
        assert_eq!(
            read(&mut file, &path),
            said("first", Some("high"), Some(1_000))
        );
        // Appended since the last read, so nothing was skipped.
        huge(2 * FIRST);
        assert_eq!(
            read(&mut file, &path),
            said("first", Some("high"), Some(1_000))
        );
        // A first read only takes the tail, past the turn's start.
        let mut fresh = Rollout::default();
        line(&path, count(2_000));
        assert_eq!(read(&mut fresh, &path), (None, None, Some(2_000)));

        huge(2 * REACH);
        assert_eq!(read(&mut file, &path), (None, None, None));
        line(&path, turn("second", "low".into()));
        line(&path, count(3_000));
        assert_eq!(
            read(&mut file, &path),
            said("second", Some("low"), Some(3_000))
        );

        append(&path, r#"{"type":"response_item","payload":""#);
        append(&path, &"a".repeat(2 * REACH as usize));
        assert_eq!(read(&mut file, &path), (None, None, None));
        append(&path, "\"}\n");
        line(&path, turn("third", Value::Null));
        assert_eq!(read(&mut file, &path), said("third", None, None));
        line(&path, count(4_000));
        assert_eq!(read(&mut file, &path), said("third", None, Some(4_000)));
    }

    #[test]
    fn limits_are_newest_by_event_time_per_id_until_they_reset() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jsonl", "b.jsonl"].map(|n| dir.path().join(n));
        let soon = T / 1000 + 3600;
        let later = T / 1000 + 7 * 86_400;
        line(
            &a,
            tokens(
                "2026-01-01T00:00:30Z",
                1,
                json!({"primary":window(12.4, 300, soon),"secondary":window(40.0, 10080, later)}),
            ),
        );
        // Older by event time, although read later.
        line(
            &b,
            tokens(
                "2025-12-31T23:00:00Z",
                1,
                json!({"limit_id":"codex","primary":window(99.0, 300, soon)}),
            ),
        );
        line(
            &b,
            tokens(
                "2026-01-01T00:02:00Z",
                1,
                json!({"limit_id":"other","primary":window(70.0, 300, soon)}),
            ),
        );
        // Says nothing about any window, so it replaces nothing.
        for empty in [
            json!({"primary":null,"secondary":null}),
            json!({}),
            json!({"primary":{"used_percent":1.0},"secondary":{"window_minutes":300}}),
        ] {
            line(&b, tokens("2026-01-01T00:03:00Z", 1, empty));
        }
        let mut rollouts = Rollouts::default();
        rollouts.read(&a).unwrap();
        rollouts.read(&b).unwrap();

        let main = |percent, minutes, resets_at: i64| FoundWindow {
            minutes,
            used_percent: percent,
            resets_at: Some(resets_at * 1000),
        };
        let limits = rollouts.limits(T);
        assert_eq!(limits.len(), 2);
        assert_eq!(
            limits[0],
            FoundLimits {
                provider: "codex".into(),
                id: "codex".into(),
                at: T,
                windows: vec![main(12.0, 300, soon), main(40.0, 10080, later)],
            }
        );
        assert_eq!(
            (limits[1].id.as_str(), limits[1].at),
            ("other", T + 120_000)
        );
        assert_eq!(limits[1].windows, vec![main(70.0, 300, soon)]);
        assert_eq!(rollouts.next_reset(T), Some(Duration::from_secs(3601)));

        // One that started again keeps its place with the time it did.
        assert_eq!(rollouts.limits(soon * 1000), limits);
        assert_eq!(
            rollouts.next_reset(soon * 1000),
            Some(Duration::from_secs((later - soon) as u64 + 1))
        );
        let week = 7 * 86_400;
        let after = rollouts.limits((soon + week) * 1000);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].windows, vec![main(40.0, 10080, later)]);
        assert!(rollouts.limits((later + week) * 1000).is_empty());
        assert_eq!(rollouts.next_reset((later + week) * 1000), None);
    }

    #[test]
    fn a_window_without_a_reset_time_ends_with_its_own_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        line(
            &path,
            tokens(
                "2026-01-01T00:00:00Z",
                1,
                json!({"primary":{"used_percent":5.0,"window_minutes":300,"resets_at":null}}),
            ),
        );
        let mut rollouts = Rollouts::default();
        rollouts.read(&path).unwrap();
        assert_eq!(
            rollouts.limits(T + 300 * 60_000 - 1)[0].windows[0].resets_at,
            None
        );
        assert_eq!(
            rollouts.limits(T + 300 * 60_000)[0].windows[0].resets_at,
            Some(T + 300 * 60_000)
        );
    }

    #[test]
    fn only_the_sessions_own_rollout_in_the_codex_home_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let name = format!("rollout-2026-01-01T00-00-00-{ID}.jsonl");
        let own = dir.path().join("sessions/2026").join(&name);
        assert!(owned(&homes, ID, &own));
        for bad in [
            dir.path().join("auth.json"),
            dir.path().join("sessions/rollout-other.jsonl"),
            dir.path().join("sessions/../..").join(&name),
            PathBuf::from("/elsewhere").join(&name),
            PathBuf::from(&name),
        ] {
            assert!(!owned(&homes, ID, &bad), "{bad:?}");
        }
    }

    #[test]
    fn listed_sessions_and_the_account_get_numbers_from_the_indexed_rollouts() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let project = Project::new(home).unwrap();
        let path = home.join(format!("rollout-2026-01-01T00-00-00-{ID}.jsonl"));
        line(&path, turn("fixture-model", "medium".into()));
        let rate = json!({"primary":window(3.0, 300, T / 1000 + 3600)});
        line(&path, tokens("2026-01-01T00:00:01Z", 20_100, rate.clone()));
        let db = rusqlite::Connection::open(home.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,cwd TEXT,name TEXT,git_branch TEXT,source TEXT,originator TEXT,
            created_at_ms INTEGER,created_at INTEGER,updated_at_ms INTEGER,updated_at INTEGER,recency_at_ms INTEGER,archived INTEGER,
            agent_path TEXT,agent_role TEXT,attached_thread_parent_id TEXT,thread_source TEXT,rollout_path TEXT)").unwrap();
        db.execute(
            "INSERT INTO threads VALUES(?1,?2,NULL,NULL,'cli',NULL,?4,0,?4,0,?4,0,NULL,NULL,NULL,'user',?3)",
            rusqlite::params![ID, home.to_str(), path.to_str(), T],
        )
        .unwrap();
        let mut codex = Codex::default();
        let mut scan = Scan::default();
        let mut snapshot = |codex: &mut Codex, now| {
            codex.content(home, &project, &mut scan);
            let mut found = scan.clone().snapshot(String::new(), PAGE, now);
            codex.measure(&mut found, now);
            found
        };
        let first = snapshot(&mut codex, T);
        let value = serde_json::to_value(&first).unwrap();
        let row = &value["sessions"][0];
        assert_eq!(row["model"], "fixture-model");
        assert_eq!(row["effort"], "medium");
        assert_eq!(row["context"], json!({"tokens":20000,"window":272000}));
        assert!(row.get("rollout").is_none());
        assert_eq!(value["limits"][0]["windows"][0]["usedPercent"], 3.0);
        assert_eq!(value["limits"][0]["windows"][0]["resetsAt"], T + 3_600_000);
        assert_eq!(codex.next_reset(T), Some(Duration::from_secs(3601)));

        // Another answer that changes nothing visible sends nothing.
        line(&path, tokens("2026-01-01T00:00:40Z", 20_300, rate));
        assert_eq!(snapshot(&mut codex, T), first);

        // A session in a Terax tab leaves the list; its pane keeps the numbers.
        let key = format!("codex:{ID}");
        let mut tabbed = Scan::default();
        codex.content(home, &project, &mut tabbed);
        tabbed.panes.push(FoundPane {
            pty_id: 1,
            tab_id: Some(1),
            leaf_id: Some(1),
            project_root: None,
            worktree: None,
            branch: None,
            key: Some(key.clone()),
            title_match: None,
            model: None,
            effort: None,
            context: None,
            active_at: 0,
            rollout: None,
        });
        tabbed.exclude_managed(&BTreeSet::from([key]), Some(&Default::default()), 0);
        let mut found = tabbed.snapshot(String::new(), PAGE, T);
        codex.measure(&mut found, T);
        assert!(found.sessions.is_empty());
        assert_eq!(found.panes[0].model.as_deref(), Some("fixture-model"));
        assert_eq!(found.panes[0].context, first.sessions[0].context);

        // Limits belong to the account, listed session or not.
        let mut hidden = FoundSessions::default();
        codex.measure(&mut hidden, T);
        assert_eq!(hidden.limits, first.limits);
        let again = snapshot(&mut codex, T + 3_600_000).limits;
        assert_eq!(again[0].windows[0].resets_at, Some(T + 3_600_000));
    }
}
