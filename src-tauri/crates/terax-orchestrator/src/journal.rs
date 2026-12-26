use super::*;
use std::io::{self, Read, Write};
use std::path::PathBuf;

const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Whole answers beyond their preview, newest first. Every save writes them.
const MAX_TEXT: usize = 1024 * 1024;

/// A journal this version cannot read. It is kept, never opened or changed.
#[derive(Clone, Debug, PartialEq)]
pub struct SetAside {
    pub path: String,
    pub newer: bool,
}

pub trait Store {
    fn load(&self) -> io::Result<Option<Vec<u8>>>;
    fn replace(&self, bytes: &[u8]) -> io::Result<()>;
    fn set_aside(&self, label: &str) -> io::Result<String>;
}

pub struct Journal(pub PathBuf);

impl Store for Journal {
    fn load(&self) -> io::Result<Option<Vec<u8>>> {
        let file = match std::fs::File::open(&self.0) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let mut bytes = vec![];
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }
    fn replace(&self, bytes: &[u8]) -> io::Result<()> {
        let dir = self
            .0
            .parent()
            .ok_or_else(|| io::Error::other("Missing directory"))?;
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(&self.0)?;
        Ok(())
    }
    fn set_aside(&self, label: &str) -> io::Result<String> {
        let dir = self
            .0
            .parent()
            .ok_or_else(|| io::Error::other("Missing directory"))?;
        let stem = self.0.file_stem().unwrap_or_default().to_string_lossy();
        let temp = tempfile::Builder::new()
            .prefix(&format!("{stem}.{label}."))
            .suffix(".json")
            .tempfile_in(dir)?;
        let (_, path) = temp.keep()?;
        std::fs::rename(&self.0, &path)?;
        Ok(path.display().to_string())
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    data: Data,
}

fn newer(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Version {
        version: u64,
    }
    serde_json::from_slice::<Version>(bytes).is_ok_and(|v| v.version > 1)
}

fn internal(e: impl std::fmt::Display) -> OrchError {
    error(Code::Internal, format!("Orchestration journal: {e}"))
}

impl Record {
    fn persisted(&self) -> Self {
        let mut agent = self.agent.clone();
        agent.surface = Surface::Headless;
        agent.usage = None;
        agent.error = None;
        agent.observed = Observed::Live;
        if !ended(agent.phase) {
            agent.phase = AgentPhase::Starting;
            agent.phase_since = agent.started_at;
        }
        Self {
            agent,
            endpoint: self.endpoint.clone(),
            ceiling: self.ceiling,
            turn: self.turn,
            last_native_turn: self.last_native_turn.clone(),
            typed: self.typed,
            reader: self.reader,
            plan: self.plan,
            // A live stop may still need a SessionStart hook to identify the
            // process. A restarted host must never authorize its initial task.
            worker_hash: if self.agent.kind == AgentKind::Claude
                && !self.typed
                && self.before_stop == Some(AgentPhase::Starting)
            {
                None
            } else {
                self.worker_hash.clone()
            },
            hook_session: self.hook_session.clone(),
            final_ids: self.final_ids.clone(),
            before_stop: None,
            text: None,
            whole: None,
            ending: None,
            received_turn: self.received_turn,
        }
    }
}

impl State {
    pub(super) fn changed(&self, previous: &State) -> bool {
        let a = &self.data;
        let b = &previous.data;
        a.serial != b.serial
            || a.workers != b.workers
            || a.messages != b.messages
            || a.starts != b.starts
            || a.sends != b.sends
            || a.records.len() != b.records.len()
            || a.records
                .iter()
                .zip(&b.records)
                .any(|((id, r), (old_id, old))| {
                    id != old_id || (r != old && r.persisted() != old.persisted())
                })
    }

    // Reserve cursor values ahead of transient events. Recovery skips the unused suffix.
    pub(super) fn reservation(&self) -> Result<u64> {
        let upper = self.data.seq + 65536;
        if upper >= 1 << 53 {
            return Err(internal("Cursor range exhausted"));
        }
        Ok(upper)
    }

    pub fn save(&self, store: &impl Store) -> Result<()> {
        let mut data = Data {
            workers: self.data.workers.clone(),
            records: self
                .data
                .records
                .iter()
                .map(|(id, r)| (id.clone(), r.persisted()))
                .collect(),
            // Prompt lifetimes end with the host. A queued notice cannot outlive one.
            messages: self
                .data
                .messages
                .iter()
                .filter(|(_, m)| m.notice.is_none())
                .map(|(id, m)| (id.clone(), m.clone()))
                .collect(),
            starts: self.data.starts.clone(),
            sends: self.data.sends.clone(),
            serial: self.data.serial,
            seq: self.reservation()?,
        };
        let mut long: Vec<_> = self
            .data
            .records
            .iter()
            .filter_map(|(id, r)| {
                let result = r.agent.last_result.as_ref().filter(|r| r.truncated)?;
                Some((result.at, id, r.text.as_ref()?))
            })
            .collect();
        long.sort_unstable_by_key(|(at, ..)| std::cmp::Reverse(*at));
        let mut room = MAX_TEXT;
        for (_, id, text) in long {
            let Some(rest) = room.checked_sub(text.len()) else {
                break;
            };
            room = rest;
            if let Some(r) = data.records.get_mut(id) {
                r.whole = Some(text.clone());
            }
        }
        let mut snapshot = Snapshot { version: 1, data };
        let mut bytes = serde_json::to_vec(&snapshot).map_err(internal)?;
        if bytes.len() > MAX_BYTES && room < MAX_TEXT {
            for r in snapshot.data.records.values_mut() {
                r.whole = None;
            }
            bytes = serde_json::to_vec(&snapshot).map_err(internal)?;
        }
        if bytes.len() > MAX_BYTES {
            return Err(internal("Snapshot size limit reached"));
        }
        store.replace(&bytes).map_err(|e| {
            let reason = if e.kind() == io::ErrorKind::StorageFull {
                "the disk is full".into()
            } else {
                e.to_string()
            };
            error(
                Code::Internal,
                format!("Terax could not save this, {reason}. Check the disk and try again."),
            )
        })
    }

    pub fn load(store: &impl Store, now: u64) -> Result<Self> {
        let Some(bytes) = store.load().map_err(internal)? else {
            return Ok(Self::default());
        };
        let snapshot = if bytes.len() > MAX_BYTES {
            None
        } else {
            serde_json::from_slice::<Snapshot>(&bytes).ok()
        };
        let Some(Snapshot {
            version: 1,
            mut data,
        }) = snapshot.filter(|s| s.data.valid())
        else {
            let newer = newer(&bytes);
            let path = store
                .set_aside(if newer { "newer" } else { "damaged" })
                .map_err(internal)?;
            log::error!("Orchestration journal set aside at {path}");
            return Ok(Self {
                set_aside: Some(SetAside { path, newer }),
                ..Self::default()
            });
        };
        data.workers.prune(now);
        for r in data.records.values_mut() {
            // Recover known worker identities from journals predating the index.
            data.workers.record(r, now);
            r.text = r.whole.take();
            let done = r.done();
            let a = &mut r.agent;
            // The journal doesn't record the reader's tool set. Older workers
            // with this ceiling may have a shell, so don't accept new grants
            // or treat them as proven readers after restart.
            if r.ceiling.fs == FsAccess::ReadOnly
                && !r.ceiling.network
                && r.ceiling.approvals == ApprovalMode::Ask
                && ((a.kind == AgentKind::Claude && a.parent.is_some())
                    || (a.kind == AgentKind::Codex && r.typed))
            {
                r.reader = ReaderStatus::Unverified;
            }
            a.queued_messages = 0;
            if done && a.phase == AgentPhase::Lost {
                a.phase = AgentPhase::Stopped;
            }
            // Its terminal closed with Terax. The same session can come back
            // in a new one and take its results and workers over.
            if r.typed && r.endpoint.as_deref() == Some("claude:pane") && !ended(a.phase) {
                a.phase = AgentPhase::Stopped;
                a.phase_since = now;
            }
            if !ended(a.phase) {
                a.phase_since = now;
                if a.kind == AgentKind::Claude
                    && !r.typed
                    && r.worker_hash.is_none()
                    && (a.native.is_none() || r.endpoint.as_deref() == Some("claude:bg"))
                {
                    let reason =
                        "Claude launch unverified. Check the session in Claude Code before retrying.";
                    a.observed = Observed::Stale {
                        since: now,
                        reason: reason.into(),
                    };
                    a.error = Some(error(Code::AgentUnavailable, reason));
                } else if a.native.is_none() && r.worker_hash.is_none() {
                    a.phase = AgentPhase::Lost;
                } else {
                    a.observed = Observed::Stale {
                        since: now,
                        reason: "Terax has not heard from this agent since it opened.".into(),
                    };
                }
            }
        }
        let mut unconfirmed = vec![];
        data.messages.retain(|id, m| {
            let record = data.records.get_mut(&m.target).unwrap();
            let a = &mut record.agent;
            if m.delivery == Delivery::Sent && (!m.wake || m.results.is_empty()) {
                unconfirmed.push((m.target.clone(), id.clone()));
                return true;
            }
            if ended(a.phase) && !(record.typed && !m.results.is_empty()) {
                return false;
            }
            // A client message ID correlates a receipt, but does not prevent
            // a second provider turn. Only never-sent wakes can auto-resume.
            if m.wake && m.delivery == Delivery::Sent {
                m.manual_only = true;
                m.delivery = Delivery::Queued;
            }
            if m.delivery == Delivery::Queued {
                a.queued_messages += 1;
            }
            true
        });
        let mut state = Self {
            data,
            ..Self::default()
        };
        for (target, id) in unconfirmed {
            state.settle(
                &target,
                &id,
                Some(error(
                    Code::ConnectorDown,
                    "Delivery unconfirmed after restart. Message was not resent.",
                )),
            )?;
        }
        let ended_ids: Vec<_> = state
            .agents()
            .filter(|a| ended(a.phase))
            .map(|a| a.id.clone())
            .collect();
        for id in ended_ids {
            state.detach(&id)
        }
        state.prune(now);
        Ok(state)
    }
}

impl Data {
    fn valid(&self) -> bool {
        self.serial < 1 << 48
            && self.seq < 1 << 53
            && self.workers.valid()
            && self.records.iter().all(|(id, r)| {
                let a = &r.agent;
                id == &a.id
                    && !id.is_empty()
                    && r.turn < u32::MAX
                    && a.native.is_some() == r.endpoint.is_some()
                    && a.parent.as_ref().is_none_or(|p| {
                        self.records.get(p).is_none_or(|parent| {
                            parent.agent.depth.checked_add(1) == Some(a.depth)
                                && parent.agent.project_root == a.project_root
                                && parent.agent.root == a.root
                        })
                    })
            })
            && self.messages.values().all(|m| {
                self.records.contains_key(&m.target)
                    && matches!(m.delivery, Delivery::Queued | Delivery::Sent)
            })
    }
}
