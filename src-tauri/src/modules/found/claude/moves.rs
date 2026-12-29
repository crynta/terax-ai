//! Display lineage only. Handover records never grant tool or pane authority.
use super::*;

/// Between the copy and the last line of its original.
const HANDOVER: i64 = 10_000;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Move {
    session_id: String,
    moved_from_session_id: String,
    resume_session_id: String,
    /// Carried on from a terminal that closed. The copy's own file names the
    /// original. A person's fork has neither this nor a job.
    interactive_lineage: Option<bool>,
    created_at: Option<String>,
}

#[derive(Default)]
pub(super) struct Moves {
    moved: BTreeMap<String, BTreeSet<String>>,
    /// Session id of each background copy, and when it was made.
    copies: BTreeMap<String, i64>,
}

/// One row for both, under the name and place of `to`.
fn join(scan: &mut Scan, from: &str, to: &str) -> FoundSession {
    let old = scan.rows.remove(from).unwrap();
    let current = scan.rows.get_mut(to).unwrap();
    if current.name.is_none() {
        current.name.clone_from(&old.name);
    }
    current.started_at = match (current.started_at, old.started_at) {
        (0, n) | (n, 0) => n,
        (a, b) => a.min(b),
    };
    current.last_active_at = current.last_active_at.max(old.last_active_at);
    current.unanswered &= old.unanswered;
    for key in old.joined.iter().chain([&old.key]) {
        if !current.joined.contains(key) {
            current.joined.push(key.clone());
        }
    }
    old
}

impl Moves {
    pub fn read(home: &Path) -> Self {
        let mut result = Self::default();
        for dir in entries(&home.join("jobs")) {
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Some(m) = small(&dir.join("state.json"), 128 * 1024)
                .and_then(|b| serde_json::from_slice::<Move>(&b).ok())
            else {
                continue;
            };
            if !valid_thread_id(&m.session_id)
                || dir.file_name().and_then(|n| n.to_str()) != Some(&m.session_id[..8])
            {
                continue;
            }
            if m.moved_from_session_id.is_empty() {
                let made = m
                    .created_at
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok());
                if let (Some(true), Some(at)) = (m.interactive_lineage, made) {
                    result.copies.insert(m.session_id, at.timestamp_millis());
                }
                continue;
            }
            if !valid_thread_id(&m.moved_from_session_id)
                || m.session_id == m.moved_from_session_id
                || ![m.session_id.as_str(), m.moved_from_session_id.as_str()]
                    .contains(&m.resume_session_id.as_str())
            {
                continue;
            }
            result
                .moved
                .entry(format!("claude:{}", m.moved_from_session_id))
                .or_default()
                .insert(format!("claude:{}", m.session_id));
        }
        result
    }

    /// Closing a terminal with work in it leaves the original behind and a
    /// copy that goes on. The one that was used last stands for both. A live
    /// writer never disappears, and two that both went on stay two.
    fn join_copies(&self, scan: &mut Scan, files: &BTreeMap<PathBuf, Cached>) {
        let mut open: Vec<_> = files
            .values()
            .filter_map(|file| {
                let made = *self.copies.get(&file.row.session_id)?;
                let source = file.source.as_ref().filter(|s| valid_thread_id(s))?;
                (*source != file.row.session_id)
                    .then(|| (file.row.key.clone(), format!("claude:{source}"), made))
            })
            .collect();
        // Newest first, so a copy of a copy meets its own source.
        open.sort_by_key(|(_, _, made)| std::cmp::Reverse(*made));
        open.retain(|(copy, source, _)| {
            let (Some(a), Some(b)) = (scan.rows.get(copy), scan.rows.get(source)) else {
                return false;
            };
            let behind = a.presence == FoundPresence::Saved
                && (b.presence != FoundPresence::Saved || b.last_active_at > a.last_active_at);
            if behind {
                join(scan, copy, source);
            }
            !behind
        });
        for (copy, source, made) in &open {
            let alone = open.iter().filter(|(_, other, _)| other == source).count() == 1;
            let left = scan.rows.get(source).is_some_and(|r| {
                r.presence == FoundPresence::Saved && r.last_active_at <= made + HANDOVER
            });
            if alone && left {
                let row = join(scan, source, copy);
                scan.behind.insert(source.clone(), row);
            }
        }
    }

    pub fn collapse(&self, scan: &mut Scan, files: &BTreeMap<PathBuf, Cached>) {
        self.join_copies(scan, files);
        for from in self.moved.keys() {
            let mut to = from;
            let mut visited = BTreeSet::new();
            while let Some(next) = self.moved.get(to) {
                if visited.len() == 32
                    || !visited.insert(to)
                    || next.len() != 1
                    || scan
                        .rows
                        .get(to)
                        .is_some_and(|r| r.presence != FoundPresence::Saved)
                {
                    break;
                }
                to = next.first().unwrap();
            }
            if self.moved.contains_key(to) || to == from {
                continue;
            }
            let Some(old) = scan.rows.get(from) else {
                continue;
            };
            if old.presence != FoundPresence::Saved || !scan.rows.contains_key(to) {
                continue;
            }
            let to = to.clone();
            join(scan, from, &to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OLD: &str = "16916916-9169-4169-8169-169169169169";
    const NEW: &str = "a614646f-554d-4cdc-95be-4e78cca491e3";
    const FORK: &str = "b614646f-554d-4cdc-95be-4e78cca491e3";
    fn job(home: &Path, old: &str, new: &str) {
        let dir = home.join("jobs").join(&new[..8]);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("state.json"),
            serde_json::json!({"sessionId":new,"movedFromSessionId":old,"resumeSessionId":new})
                .to_string(),
        )
        .unwrap();
    }
    #[test]
    fn proven_handover_is_one_conversation_with_its_original_time() {
        let home = tempfile::tempdir().unwrap();
        let project = Project::new(home.path()).unwrap();
        let mut old = project
            .row("claude", OLD, home.path().to_str().unwrap())
            .unwrap();
        let mut new = project
            .row("claude", NEW, home.path().to_str().unwrap())
            .unwrap();
        old.name = Some("Synthetic shared title".into());
        old.started_at = 10;
        old.last_active_at = 20;
        new.name = old.name.clone();
        new.started_at = 30;
        new.last_active_at = 40;
        new.place = FoundPlace::Background;
        new.presence = FoundPresence::Open;
        new.action = FoundAction::Attach;
        let mut scan = Scan::default();
        scan.rows.insert(old.key.clone(), old.clone());
        scan.rows.insert(new.key.clone(), new);
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(scan.rows.len(), 2, "title equality is not lineage");
        job(home.path(), OLD, NEW);
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(scan.rows.len(), 1);
        let row = &scan.rows[&format!("claude:{NEW}")];
        assert_eq!((row.started_at, row.last_active_at), (10, 40));
        assert_eq!(row.action, FoundAction::Attach);
        assert_eq!(
            crate::modules::found::command(row.clone()).unwrap().0,
            ["claude", "attach", &NEW[..8]]
        );
        scan.rows.insert(old.key.clone(), old.clone());
        job(home.path(), OLD, FORK);
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(scan.rows.len(), 2, "ambiguous successors remain separate");
        fs::remove_dir_all(home.path().join("jobs").join(&FORK[..8])).unwrap();
        scan.rows.get_mut(&old.key).unwrap().presence = FoundPresence::Working;
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(scan.rows.len(), 2, "a live writer remains visible");
        scan.rows.get_mut(&old.key).unwrap().presence = FoundPresence::Saved;
        job(home.path(), NEW, OLD);
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(scan.rows.len(), 2, "cycles never merge");
    }
    #[test]
    fn chains_do_not_cross_ambiguity_live_writers_or_missing_destinations() {
        let home = tempfile::tempdir().unwrap();
        let project = Project::new(home.path()).unwrap();
        let mut scan = Scan::default();
        for id in [OLD, NEW, FORK] {
            let row = project
                .row("claude", id, home.path().to_str().unwrap())
                .unwrap();
            scan.rows.insert(row.key.clone(), row);
        }
        job(home.path(), OLD, NEW);
        job(home.path(), NEW, FORK);
        scan.rows
            .get_mut(&format!("claude:{NEW}"))
            .unwrap()
            .presence = FoundPresence::Working;
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(
            scan.rows.len(),
            3,
            "a chain cannot skip a live intermediate writer"
        );
        scan.rows
            .get_mut(&format!("claude:{NEW}"))
            .unwrap()
            .presence = FoundPresence::Saved;
        let extra = "c614646f-554d-4cdc-95be-4e78cca491e3";
        job(home.path(), NEW, extra);
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(scan.rows.len(), 3, "a chain cannot terminate at a fork");
        fs::remove_dir_all(home.path().join("jobs").join(&extra[..8])).unwrap();
        scan.rows.remove(&format!("claude:{FORK}"));
        Moves::read(home.path()).collapse(&mut scan, &BTreeMap::new());
        assert_eq!(
            scan.rows.len(),
            2,
            "an absent destination cannot swallow history"
        );
    }

    /// An original, and the copy Claude makes of it when its terminal closes.
    fn copied(home: &Path, n: u8, from: &str, last: i64, scan: &mut Scan) -> (String, Cached) {
        let id = format!("{n:08}-554d-4cdc-95be-4e78cca491e3");
        let dir = home.join("jobs").join(&id[..8]);
        fs::create_dir_all(&dir).unwrap();
        let state = serde_json::json!({"sessionId":id,"resumeSessionId":id,
            "interactiveLineage":true,"createdAt":"1970-01-01T00:16:40.000Z"});
        fs::write(dir.join("state.json"), state.to_string()).unwrap();
        let mut row = Project::new(home)
            .unwrap()
            .row("claude", &id, home.to_str().unwrap())
            .unwrap();
        row.last_active_at = last;
        scan.rows.insert(row.key.clone(), row.clone());
        let file = Cached {
            modified: SystemTime::now(),
            len: 1,
            end: None,
            source: Some(from.into()),
            row,
        };
        (id, file)
    }

    #[test]
    fn a_background_copy_and_its_original_are_one_row_of_whoever_went_on() {
        let home = tempfile::tempdir().unwrap();
        let project = Project::new(home.path()).unwrap();
        let key = format!("claude:{OLD}");
        let mut scan = Scan::default();
        let mut row = project
            .row("claude", OLD, home.path().to_str().unwrap())
            .unwrap();
        // The copies were made at 1,000,000. The original went on since.
        row.last_active_at = 9_000_000;
        scan.rows.insert(key.clone(), row);
        let mut files = BTreeMap::new();
        let mut ids = Vec::new();
        for n in [1, 2] {
            let (id, file) = copied(home.path(), n, OLD, 2_000_000 * i64::from(n), &mut scan);
            files.insert(PathBuf::from(&id), file);
            ids.push(format!("claude:{id}"));
        }
        let moves = Moves::read(home.path());
        let joined = |scan: &Scan| {
            let mut next = scan.clone();
            moves.collapse(&mut next, &files);
            moves.collapse(&mut next, &files);
            next
        };
        let one = joined(&scan);
        assert_eq!(one.rows.keys().collect::<Vec<_>>(), [&key]);
        assert_eq!(one.rows[&key].joined.len(), 2);

        // A copy that still works is its own row.
        let mut busy = scan.clone();
        busy.rows.get_mut(&ids[0]).unwrap().presence = FoundPresence::Working;
        assert_eq!(joined(&busy).rows.len(), 2);

        // Both went on after the split: neither holds all of it.
        let mut both = scan.clone();
        both.rows.get_mut(&ids[1]).unwrap().last_active_at = 10_000_000;
        assert_eq!(joined(&both).rows.len(), 2);

        // Nobody came back to the original, so the copy is the conversation.
        let mut left = scan.clone();
        left.rows.remove(&ids[1]);
        left.rows.get_mut(&key).unwrap().last_active_at = 1_000_100;
        let left = joined(&left);
        assert_eq!(left.rows.keys().collect::<Vec<_>>(), [&ids[0]]);
        assert_eq!(left.rows[&ids[0]].joined, std::slice::from_ref(&key));
        assert!(
            left.behind.contains_key(&key),
            "its pane can still continue it"
        );
    }

    #[test]
    fn a_fork_or_a_copy_without_a_named_original_stays_apart() {
        let home = tempfile::tempdir().unwrap();
        let project = Project::new(home.path()).unwrap();
        let mut scan = Scan::default();
        let mut row = project
            .row("claude", OLD, home.path().to_str().unwrap())
            .unwrap();
        row.presence = FoundPresence::Idle;
        scan.rows.insert(row.key.clone(), row);
        let (id, mut file) = copied(home.path(), 1, OLD, 2_000_000, &mut scan);
        let path = PathBuf::from(&id);
        // The link is in the job, but the file names nobody.
        let source = file.source.take();
        let mut files = BTreeMap::from([(path.clone(), file)]);
        Moves::read(home.path()).collapse(&mut scan, &files);
        assert_eq!(scan.rows.len(), 2);
        // The file names an original, but no job says it was carried on.
        files.get_mut(&path).unwrap().source = source;
        fs::remove_dir_all(home.path().join("jobs")).unwrap();
        Moves::read(home.path()).collapse(&mut scan, &files);
        assert_eq!(scan.rows.len(), 2, "a fork is another conversation");
    }

    #[test]
    fn the_original_is_the_last_fork_a_transcript_names() {
        let mut record = Transcript::default();
        record.consume(
            serde_json::json!({"type":"derived-from","sessions":[
                {"type":"claude_code_session","id":NEW,"via":"fork"},
                {"type":"claude_code_session","id":OLD,"via":"compact"},
                {"type":"claude_code_session","id":OLD,"via":"fork"}]})
            .to_string()
            .as_bytes(),
        );
        assert_eq!(record.source.as_deref(), Some(OLD));
        record.consume(br#"{"type":"ai-title","aiTitle":"Kept","sessions":7}"#);
        assert_eq!(record.ai.as_deref(), Some("Kept"));
        assert_eq!(record.source.as_deref(), Some(OLD));
    }
}
