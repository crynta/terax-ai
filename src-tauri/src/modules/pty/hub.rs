//! The PTY transport hub: one thread for the whole process, serving every
//! webview's multiplexed output stream.
//!
//! The frontend keeps exactly one `poll` request outstanding per webview. The
//! hub holds that request's responder until at least one attached PTY is due
//! according to its presentation class, then answers with framed data for every
//! PTY whose deadline is within one interactive tick (aligned wakeups).
//! Acknowledgements ride on the next poll; an ack-only request is the exception.
//!
//! All scheduling state is owned by [`HubCore`], which is plain data driven by
//! explicit time, so it is tested without threads or a webview. [`Hub`] is the
//! thin shell: an inbox, a wake-up, and the thread that runs the core.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::gate::StreamTokens;
use super::output::MAX_IN_FLIGHT_BYTES;
#[cfg(test)]
use super::presentation::IMMEDIATE_BYTES;
use super::presentation::{coalesce_delay, PresentationClass, ALIGN_WINDOW};
use super::queue::{Deadline, NativeControl, OutputQueue, Summary};
use super::wake::Wake;
use super::wire::{Ack, ResponseBuilder, StreamRequest, MAX_FRAME_PAYLOAD};
use crate::modules::stream_admission::os_token;
#[cfg(test)]
use crate::modules::stream_admission::{random_token, TOKEN_UNAVAILABLE};

/// A held poll is answered with an empty response this often, so a webview
/// that silently dropped the request recovers and an idle stream proves life.
pub(super) const KEEPALIVE: Duration = Duration::from_secs(30);
/// At most this much of one terminal goes into one response. Half the credit
/// window leaves room to send the next batch while the frontend is still
/// parsing this one, so a flood pipelines instead of ping-ponging, and several
/// floods share a response.
const PER_PTY_RESPONSE_BYTES: usize = MAX_IN_FLIGHT_BYTES / 2;
/// Guard against a zero-length sleep when the next deadline is already due
/// but could not be served (for example, the queue closed concurrently).
const MIN_SLEEP: Duration = Duration::from_millis(1);

pub(super) const STATUS_OK: u16 = 200;
pub(super) const STATUS_FORBIDDEN: u16 = 403;
pub(super) const STATUS_SUPERSEDED: u16 = 409;
pub(super) const STATUS_GONE: u16 = 410;

pub(super) trait Reply: Send {
    fn send(self: Box<Self>, status: u16, body: Vec<u8>);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Endpoint {
    Poll,
    Ack,
}

#[cfg(all(test, windows))]
type SmokeClasses = HashMap<u32, (PresentationClass, Option<PresentationClass>)>;

pub(super) enum Command {
    /// A page (re)attaches: new token, previous held poll released, and every
    /// PTY of the webview detached until the new page acknowledges it. When no
    /// unguessable token can be made the stream stays closed and the reply
    /// carries why.
    OpenStream {
        label: Arc<str>,
        reply: Box<dyn FnOnce(Result<u64, &'static str>) + Send>,
    },
    /// The page navigated away. Its token dies with it.
    ResetWebview {
        label: Arc<str>,
    },
    RemoveWebview {
        label: Arc<str>,
    },
    Register {
        id: u32,
        label: Arc<str>,
        queue: Arc<OutputQueue>,
        class: PresentationClass,
    },
    Unregister {
        id: u32,
    },
    /// `seq` is the frontend's counter for presentation reports. Commands run
    /// on a multi-threaded runtime and can arrive out of order, so each
    /// terminal keeps the class of the newest report that named it.
    SetPresentation {
        label: Arc<str>,
        ids: Vec<u32>,
        class: PresentationClass,
        seq: u64,
    },
    WindowHidden {
        label: Arc<str>,
        hidden: bool,
    },
    #[cfg(all(test, windows))]
    SmokePresentation {
        label: Arc<str>,
        ids: [u32; 10],
        reply: tokio::sync::oneshot::Sender<SmokeClasses>,
    },
    Request {
        label: Arc<str>,
        endpoint: Endpoint,
        request: StreamRequest,
        reply: Box<dyn Reply>,
    },
}

#[derive(Default)]
pub(super) struct HubStats {
    wakeups: AtomicU64,
    polls: AtomicU64,
    ack_requests: AtomicU64,
    rejected_requests: AtomicU64,
    responses: AtomicU64,
    keepalives: AtomicU64,
    data_frames: AtomicU64,
    data_bytes: AtomicU64,
    sync_frames: AtomicU64,
    exit_frames: AtomicU64,
    failed_frames: AtomicU64,
    unknown_acks: AtomicU64,
}

impl HubStats {
    fn bump(counter: &AtomicU64, by: u64) {
        counter.fetch_add(by, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> HubDiagnostics {
        let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        HubDiagnostics {
            wakeups: load(&self.wakeups),
            polls: load(&self.polls),
            ack_requests: load(&self.ack_requests),
            rejected_requests: load(&self.rejected_requests),
            responses: load(&self.responses),
            keepalives: load(&self.keepalives),
            data_frames: load(&self.data_frames),
            data_bytes: load(&self.data_bytes),
            sync_frames: load(&self.sync_frames),
            exit_frames: load(&self.exit_frames),
            failed_frames: load(&self.failed_frames),
            unknown_acks: load(&self.unknown_acks),
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(super) struct HubDiagnostics {
    pub(super) wakeups: u64,
    pub(super) polls: u64,
    pub(super) ack_requests: u64,
    pub(super) rejected_requests: u64,
    pub(super) responses: u64,
    pub(super) keepalives: u64,
    pub(super) data_frames: u64,
    pub(super) data_bytes: u64,
    pub(super) sync_frames: u64,
    pub(super) exit_frames: u64,
    pub(super) failed_frames: u64,
    pub(super) unknown_acks: u64,
}

struct Held {
    reply: Box<dyn Reply>,
    since: Instant,
}

#[derive(Default)]
struct Stream {
    token: Option<u64>,
    held: Option<Held>,
    /// Native window occlusion or sleep (and any frontend-reported equivalent
    /// for the whole window) overrides every per-PTY class.
    window_hidden: bool,
}

struct Entry {
    label: Arc<str>,
    queue: Arc<OutputQueue>,
    reported: PresentationClass,
    #[cfg(all(test, windows))]
    last_delivery: Option<PresentationClass>,
    /// Sequence number of the report behind `reported`; 0 until one arrives.
    reported_seq: u64,
    /// The frontend registered a receiver for this PTY on the current stream.
    attached: bool,
    /// A protocol violation to report once as a `failed` frame.
    failure: Option<&'static str>,
    /// A `failed` frame went out; no further output is delivered.
    failed: bool,
    /// `(sent, acknowledged)` when a `sync` frame was last requested, so the
    /// same wait is never nudged twice.
    nudged: Option<(u64, u64)>,
}

pub(super) type TokenSource = Box<dyn FnMut() -> Result<u64, &'static str> + Send>;

pub(super) struct HubCore {
    streams: HashMap<Arc<str>, Stream>,
    entries: HashMap<u32, Entry>,
    next_token: TokenSource,
    /// Mirror of every stream's token for the request handler, which rejects
    /// bad tokens without waking this thread. Updated before the page learns
    /// a token and as soon as one dies.
    tokens: Arc<StreamTokens>,
    stats: Arc<HubStats>,
}

impl HubCore {
    pub fn new(next_token: TokenSource, tokens: Arc<StreamTokens>, stats: Arc<HubStats>) -> Self {
        Self {
            streams: HashMap::new(),
            entries: HashMap::new(),
            next_token,
            tokens,
            stats,
        }
    }

    pub fn apply(&mut self, command: Command, now: Instant) {
        match command {
            Command::OpenStream { label, reply } => {
                let token = match (self.next_token)() {
                    Ok(token) => token,
                    Err(reason) => {
                        reply(Err(reason));
                        return;
                    }
                };
                let stream = self.streams.entry(label.clone()).or_default();
                release(stream.held.take(), STATUS_SUPERSEDED);
                stream.token = Some(token);
                self.tokens.publish(&label, token);
                self.detach(&label, now);
                reply(Ok(token));
            }
            Command::ResetWebview { label } => self.reset(&label, now),
            Command::RemoveWebview { label } => {
                self.reset(&label, now);
                self.streams.remove(&label);
                self.entries.retain(|_, entry| entry.label != label);
            }
            Command::Register {
                id,
                label,
                queue,
                class,
            } => {
                let window_hidden = self.streams.get(&label).is_some_and(|s| s.window_hidden);
                queue.set_native_visible(!window_hidden && class.is_visible(), now);
                self.entries.insert(
                    id,
                    Entry {
                        label,
                        queue,
                        reported: class,
                        #[cfg(all(test, windows))]
                        last_delivery: None,
                        reported_seq: 0,
                        attached: false,
                        failure: None,
                        failed: false,
                        nudged: None,
                    },
                );
            }
            Command::Unregister { id } => {
                let Some(entry) = self.entries.remove(&id) else {
                    return;
                };
                let empty = !self
                    .entries
                    .values()
                    .any(|other| other.label == entry.label);
                if let (true, Some(stream)) = (empty, self.streams.get_mut(&entry.label)) {
                    release(stream.held.take(), STATUS_OK);
                }
            }
            Command::SetPresentation {
                label,
                ids,
                class,
                seq,
            } => {
                let window_hidden = self.streams.get(&label).is_some_and(|s| s.window_hidden);
                for id in ids {
                    if let Some(entry) = self.entries.get_mut(&id).filter(|e| e.label == label) {
                        if seq > entry.reported_seq {
                            entry.reported = class;
                            entry.reported_seq = seq;
                            entry
                                .queue
                                .set_native_visible(!window_hidden && class.is_visible(), now);
                        }
                    }
                }
            }
            Command::WindowHidden { label, hidden } => {
                self.streams.entry(label.clone()).or_default().window_hidden = hidden;
                for entry in self.entries.values().filter(|e| e.label == label) {
                    entry
                        .queue
                        .set_native_visible(!hidden && entry.reported.is_visible(), now);
                }
            }
            #[cfg(all(test, windows))]
            Command::SmokePresentation { label, ids, reply } => {
                let stream = self.streams.get(&label).filter(|s| s.token.is_some());
                let classes = ids
                    .into_iter()
                    .filter_map(|id| {
                        let entry = self.entries.get(&id)?;
                        if entry.label != label
                            || !entry.attached
                            || entry.failed
                            || entry.failure.is_some()
                            || entry.queue.is_closed()
                        {
                            return None;
                        }
                        let class = if stream?.window_hidden {
                            PresentationClass::Occluded
                        } else {
                            entry.reported
                        };
                        Some((id, (class, entry.last_delivery)))
                    })
                    .collect();
                let _ = reply.send(classes);
            }
            Command::Request {
                label,
                endpoint,
                request,
                reply,
            } => self.request(&label, endpoint, request, reply, now),
        }
    }

    fn reset(&mut self, label: &Arc<str>, now: Instant) {
        self.tokens.revoke(label);
        if let Some(stream) = self.streams.get_mut(label) {
            stream.token = None;
            release(stream.held.take(), STATUS_GONE);
        }
        self.detach(label, now);
    }

    fn detach(&mut self, label: &Arc<str>, now: Instant) {
        for entry in self.entries.values_mut().filter(|e| &e.label == label) {
            entry.attached = false;
            #[cfg(all(test, windows))]
            {
                entry.last_delivery = None;
            }
            entry.nudged = None;
            entry.queue.restart_native(now);
        }
    }

    fn request(
        &mut self,
        label: &Arc<str>,
        endpoint: Endpoint,
        request: StreamRequest,
        reply: Box<dyn Reply>,
        now: Instant,
    ) {
        let authorized = self
            .streams
            .get(label)
            .is_some_and(|stream| stream.token == Some(request.token));
        if !authorized {
            HubStats::bump(&self.stats.rejected_requests, 1);
            reply.send(STATUS_FORBIDDEN, b"stale or missing stream token".to_vec());
            return;
        }
        self.apply_acks(label, &request.acks);
        match endpoint {
            Endpoint::Ack => {
                HubStats::bump(&self.stats.ack_requests, 1);
                reply.send(STATUS_OK, Vec::new());
            }
            Endpoint::Poll => {
                HubStats::bump(&self.stats.polls, 1);
                let stream = self.streams.get_mut(label).expect("authorized stream");
                release(stream.held.take(), STATUS_SUPERSEDED);
                stream.held = Some(Held { reply, since: now });
            }
        }
    }

    /// Cumulative acknowledgements. An entry also attaches its PTY, which is
    /// how a new receiver announces itself (a zero acknowledgement is valid).
    /// Unknown or foreign ids are ignored: they are ordinary races with close.
    fn apply_acks(&mut self, label: &Arc<str>, acks: &[Ack]) {
        for ack in acks {
            let Some(entry) = self.entries.get_mut(&ack.id).filter(|e| &e.label == label) else {
                HubStats::bump(&self.stats.unknown_acks, 1);
                continue;
            };
            entry.attached = true;
            if ack.bytes == 0 {
                continue;
            }
            if entry.queue.acknowledge(ack.bytes).is_err() {
                log::warn!(
                    "pty {}: invalid output acknowledgement {}",
                    ack.id,
                    ack.bytes
                );
                entry.failure = Some("invalid output acknowledgement boundary");
            }
        }
    }

    /// Runs the scheduler at `now` and returns when it next needs to run.
    pub fn step(&mut self, now: Instant) -> Option<Instant> {
        self.entries.retain(|_, entry| !entry.queue.is_abandoned());
        let mut next: Option<Instant> = None;
        for entry in self.entries.values() {
            if let Deadline::Armed(deadline) = entry.queue.check_deadline(now) {
                earliest(&mut next, deadline);
            }
        }
        let labels: Vec<Arc<str>> = self
            .streams
            .iter()
            .filter(|(_, stream)| stream.token.is_some() && stream.held.is_some())
            .map(|(label, _)| label.clone())
            .collect();
        for label in labels {
            self.serve(&label, now, &mut next);
        }
        next.map(|deadline| deadline.max(now + MIN_SLEEP))
    }

    fn serve(&mut self, label: &Arc<str>, now: Instant, next: &mut Option<Instant>) {
        let window_hidden = self.streams[label].window_hidden;
        let mut ids: Vec<u32> = self
            .entries
            .iter()
            .filter(|(_, entry)| &entry.label == label && entry.attached)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        let summaries: Vec<(u32, Summary)> = ids
            .iter()
            .map(|id| (*id, self.entries[id].queue.summary()))
            .collect();

        let mut body = ResponseBuilder::new();
        let mut stats = FrameStats::default();

        for (id, summary) in &summaries {
            let entry = self.entries.get_mut(id).expect("listed entry");
            if entry.failed {
                continue;
            }
            let reason = entry.failure.take().or(summary.failure);
            if let Some(reason) = reason {
                if body.push_failed(*id, reason) {
                    entry.failed = true;
                    stats.failed += 1;
                } else {
                    entry.failure = Some(reason);
                }
            }
            if summary.native && !entry.failed {
                if let Some(due) =
                    entry
                        .queue
                        .native_control(now, entry.reported, |control| match control {
                            NativeControl::Reset(offset) => body.push_native_reset(*id, offset),
                            NativeControl::Dirty => body.push_native_dirty(*id),
                        })
                {
                    earliest(next, due);
                }
            }
        }

        let mut candidates: Vec<Candidate> = summaries
            .iter()
            .filter(|(id, summary)| !self.entries[id].failed && summary.pending_len > 0)
            .filter_map(|(id, summary)| {
                let entry = &self.entries[id];
                let class = if window_hidden {
                    PresentationClass::Occluded
                } else {
                    entry.reported
                };
                Some(Candidate {
                    id: *id,
                    native: summary.native,
                    class,
                    due: due_at(class, summary, now)?,
                })
            })
            .collect();
        let horizon = now + ALIGN_WINDOW;
        if candidates.iter().any(|candidate| candidate.due <= now) {
            candidates.sort_by_key(|c| (c.due, c.class.priority(), c.id));
            let chosen: Vec<&Candidate> = candidates.iter().filter(|c| c.due <= horizon).collect();
            // Round-robin one frame per PTY so a flood cannot starve the rest
            // of the response budget.
            let mut served = vec![0usize; chosen.len()];
            loop {
                let mut progressed = false;
                for (candidate, served) in chosen.iter().zip(&mut served) {
                    if *served >= PER_PTY_RESPONSE_BYTES {
                        continue;
                    }
                    let entry = &self.entries[&candidate.id];
                    let max = MAX_FRAME_PAYLOAD.min(PER_PTY_RESPONSE_BYTES - *served);
                    let take = |out: &mut Vec<u8>, max| entry.queue.take_into(out, max, now);
                    let taken = if candidate.native {
                        body.push_native_with(candidate.id, max, take)
                    } else {
                        body.push_data_with(candidate.id, max, take)
                    };
                    if let Some(bytes) = taken {
                        #[cfg(all(test, windows))]
                        {
                            let entry = self.entries.get_mut(&candidate.id).expect("listed entry");
                            entry.last_delivery = Some(candidate.class);
                        }
                        *served += bytes;
                        stats.data_frames += 1;
                        stats.data_bytes += bytes as u64;
                        progressed = true;
                    }
                }
                if !progressed {
                    break;
                }
            }
        }

        let mut finished = Vec::new();
        for (id, summary) in &summaries {
            let entry = self.entries.get_mut(id).expect("listed entry");
            if entry.failure.is_some() {
                // A failed notification that did not fit must precede exit.
                continue;
            }
            if summary.exit_ready() {
                let code = summary.final_exit_code().unwrap_or(-1);
                if body.push_exit(*id, code) {
                    stats.exit += 1;
                    finished.push(*id);
                }
                continue;
            }
            if entry.failed || !summary.waits_for_ack() {
                continue;
            }
            let key = (summary.sent, summary.acknowledged);
            if entry.nudged != Some(key) && body.push_sync(*id) {
                entry.nudged = Some(key);
                stats.sync += 1;
            }
        }
        for id in finished {
            if let Some(entry) = self.entries.remove(&id) {
                entry.queue.mark_finished();
            }
        }

        let stream = self.streams.get_mut(label).expect("stream");
        let since = stream.held.as_ref().expect("held poll").since;
        if !body.is_empty() {
            self.stats.record(&stats);
            let held = stream.held.take().expect("held poll");
            held.reply.send(STATUS_OK, body.into_body());
            return;
        }
        let keepalive = since + KEEPALIVE;
        if now >= keepalive {
            HubStats::bump(&self.stats.keepalives, 1);
            HubStats::bump(&self.stats.responses, 1);
            let held = stream.held.take().expect("held poll");
            held.reply.send(STATUS_OK, Vec::new());
            return;
        }
        earliest(next, keepalive);
        for candidate in &candidates {
            earliest(next, candidate.due);
        }
    }
}

#[derive(Default)]
struct FrameStats {
    data_frames: u64,
    data_bytes: u64,
    sync: u64,
    exit: u64,
    failed: u64,
}

impl HubStats {
    fn record(&self, frames: &FrameStats) {
        Self::bump(&self.responses, 1);
        Self::bump(&self.data_frames, frames.data_frames);
        Self::bump(&self.data_bytes, frames.data_bytes);
        Self::bump(&self.sync_frames, frames.sync);
        Self::bump(&self.exit_frames, frames.exit);
        Self::bump(&self.failed_frames, frames.failed);
    }
}

struct Candidate {
    id: u32,
    native: bool,
    class: PresentationClass,
    due: Instant,
}

/// When this PTY's pending output must be delivered; `None` when there is
/// nothing to send or no credit to send it with.
fn due_at(class: PresentationClass, summary: &Summary, now: Instant) -> Option<Instant> {
    if summary.pending_len == 0 || summary.room == 0 {
        return None;
    }
    let since = summary.pending_since.unwrap_or(now);
    if summary.native {
        return Some(since);
    }
    let gap = summary
        .last_sent_at
        .map(|sent| since.saturating_duration_since(sent));
    Some(since + coalesce_delay(class, gap, summary.pending_len))
}

fn earliest(slot: &mut Option<Instant>, candidate: Instant) {
    *slot = Some(slot.map_or(candidate, |current| current.min(candidate)));
}

fn release(held: Option<Held>, status: u16) {
    if let Some(held) = held {
        held.reply.send(status, Vec::new());
    }
}

struct Shared {
    inbox: Mutex<Vec<Command>>,
    wake: Arc<Wake>,
    started: Once,
    stats: Arc<HubStats>,
    tokens: Arc<StreamTokens>,
}

/// Cheap, cloneable handle to the process-wide hub thread. The thread starts
/// on first use, so an app that never opens a terminal pays nothing.
#[derive(Clone)]
pub struct Hub {
    shared: Arc<Shared>,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                inbox: Mutex::new(Vec::new()),
                wake: Arc::new(Wake::default()),
                started: Once::new(),
                stats: Arc::new(HubStats::default()),
                tokens: Arc::new(StreamTokens::default()),
            }),
        }
    }

    pub(super) fn tokens(&self) -> &StreamTokens {
        &self.shared.tokens
    }

    #[cfg(test)]
    pub(super) fn started(&self) -> bool {
        self.shared.started.is_completed()
    }

    pub(super) fn wake(&self) -> Arc<Wake> {
        self.shared.wake.clone()
    }

    pub(super) fn diagnostics(&self) -> HubDiagnostics {
        self.shared.stats.snapshot()
    }

    pub(super) fn submit(&self, command: Command) {
        self.shared.started.call_once(|| {
            let shared = self.shared.clone();
            std::thread::Builder::new()
                .name("terax-pty-hub".into())
                .stack_size(256 * 1024)
                .spawn(move || run(shared))
                .expect("spawn pty hub thread");
        });
        self.shared
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(command);
        self.shared.wake.poke();
    }
}

fn run(shared: Arc<Shared>) {
    let mut core = HubCore::new(
        Box::new(os_token),
        shared.tokens.clone(),
        shared.stats.clone(),
    );
    loop {
        let commands =
            std::mem::take(&mut *shared.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let now = Instant::now();
        for command in commands {
            core.apply(command, now);
        }
        let next = core.step(Instant::now());
        HubStats::bump(&shared.stats.wakeups, 1);
        shared
            .wake
            .wait(next.map(|deadline| deadline.saturating_duration_since(Instant::now())));
    }
}

#[cfg(test)]
#[path = "tests/hub.rs"]
mod tests;
