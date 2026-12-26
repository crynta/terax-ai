use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use memchr::memchr2;
use terax_control_protocol::hook::clean_text;

#[path = "agent_title.rs"]
mod title;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const OSC_INTRO: u8 = b']';
const ST_FINAL: u8 = b'\\';

const OSC_MAX: usize = 2048;

/// Generic attention (OSC 9, or an OSC 777 that is not ours) repeats while an
/// agent waits: once the status is already `Waiting`, further requests inside
/// this window are the same moment of attention and are not re-emitted.
const ATTENTION_REPEAT: Duration = Duration::from_secs(3);

/// Terminal notifications from any program are limited to a burst per window,
/// and an identical one right after another is the same notification.
const NOTIFY_WINDOW: Duration = Duration::from_secs(10);
const NOTIFY_BURST: u8 = 5;
const NOTIFY_DUPLICATE: Duration = Duration::from_secs(1);
const MAX_NOTIFY_TITLE: usize = 256;
const MAX_NOTIFY_BODY: usize = 1024;

const DEFAULT_AGENTS: &[&str] = &["claude", "codex", "gemini", "agy", "pi", "opencode", "grok"];

/// Extensions a launcher shim or native binary carries on Windows.
const LAUNCHER_EXTENSIONS: &[&str] = &[".exe", ".cmd", ".bat", ".ps1", ".com"];

// OSC 777 marker older agent hooks emit. Legacy 3-field `notify;Terax;<event>`
// (Claude) or 4-field `notify;Terax;<agent>;<event>` (Codex/Gemini/Pi).
const TERAX_MARKER: &[u8] = b"notify;Terax;";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Ground,
    Esc,
    Osc,
    OscEsc,
    Csi,
    PrivateMode(u16),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Working,
    Waiting,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CodexStatus {
    Unknown,
    Active,
    Quiet,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Transition {
    Started { agent: String },
    Idle,
    Approval,
    Working,
    Attention,
    Finished,
    CodexDone,
    Error,
    Exited,
}

#[derive(Clone, serde::Serialize)]
pub struct AgentSignal {
    pub id: u32,
    pub kind: &'static str,
    pub agent: Option<String>,
}

impl Transition {
    pub fn into_signal(self, id: u32) -> AgentSignal {
        match self {
            Transition::Started { agent } => AgentSignal {
                id,
                kind: "started",
                agent: Some(agent),
            },
            Transition::Working => AgentSignal {
                id,
                kind: "working",
                agent: None,
            },
            Transition::Idle | Transition::CodexDone => AgentSignal {
                id,
                kind: "finished",
                agent: None,
            },
            Transition::Approval | Transition::Attention | Transition::Error => AgentSignal {
                id,
                kind: "attention",
                agent: None,
            },
            Transition::Finished => AgentSignal {
                id,
                kind: "finished",
                agent: None,
            },
            Transition::Exited => AgentSignal {
                id,
                kind: "exited",
                agent: None,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationKind {
    Bell,
    Osc9,
    Osc99,
    Osc777,
}

/// A notification a program asked the terminal to show (bell, OSC 9, OSC 99 or
/// OSC 777), from any program rather than a known agent.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TerminalNotification {
    pub kind: NotificationKind,
    pub title: Option<String>,
    pub body: String,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalNotificationEvent {
    pub pty_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub body: String,
    pub kind: NotificationKind,
}

impl TerminalNotification {
    pub fn into_event(self, pty_id: u32) -> TerminalNotificationEvent {
        TerminalNotificationEvent {
            pty_id,
            title: self.title,
            body: self.body,
            kind: self.kind,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Signal {
    Transition(Transition),
    Title(String),
    Notification(TerminalNotification),
}

/// What a structured agent hook means for the legacy state machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HookIntent {
    Start,
    Working,
    /// Tool and subagent traffic. Background hooks race the synchronous ones, so
    /// it can trail the request it belongs to and never changes the status.
    Activity,
    Attention,
    Finished,
    Quiet,
}

/// State shared between a PTY's reader thread (OSC detection) and the control
/// server (structured hooks), so the two sources agree on one agent per PTY.
#[derive(Default)]
pub struct AgentLink {
    // Display hints only. Never used to authenticate hooks or grant access.
    pub(crate) display: Mutex<DisplayHints>,
    discovery: std::sync::Weak<crate::modules::found::Discovery>,
    run: Mutex<u64>,
    armed: AtomicBool,
    hooked: AtomicBool,
    waiting: AtomicBool,
    working: AtomicBool,
    asked: AtomicU32,
}

#[derive(Default, Clone)]
pub(crate) struct DisplayHints {
    pub key: Option<String>,
    pub cwd: Option<String>,
    pub codex_title: Option<(u32, String)>,
}

impl AgentLink {
    #[cfg(test)]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(super) fn with_discovery(discovery: &Arc<crate::modules::found::Discovery>) -> Arc<Self> {
        Arc::new(Self {
            discovery: Arc::downgrade(discovery),
            ..Default::default()
        })
    }

    fn set_codex_title(&self, next: Option<(u32, String)>) {
        let mut hints = self.display.lock().unwrap();
        if hints.codex_title != next {
            hints.codex_title = next;
            if let Some(discovery) = self.discovery.upgrade() {
                discovery.wake();
            }
        }
    }

    pub fn is_armed(&self) -> bool {
        self.armed.load(Ordering::Acquire)
    }

    /// True once a structured hook has reported for the running agent; OSC
    /// state hints are redundant from then on.
    pub fn is_hooked(&self) -> bool {
        self.hooked.load(Ordering::Acquire)
    }

    /// A permission or a question opened.
    pub fn ask(&self) {
        self.asked.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn asked(&self) -> u32 {
        self.asked.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub fn left(&self) {
        self.disarm();
    }

    fn arm(&self) -> bool {
        self.arm_run(&mut self.run.lock().unwrap())
    }

    fn arm_run(&self, run: &mut u64) -> bool {
        if self.is_armed() {
            return false;
        }
        *run += 1;
        self.hooked.store(false, Ordering::Release);
        self.waiting.store(false, Ordering::Release);
        self.working.store(false, Ordering::Release);
        self.armed.store(true, Ordering::Release);
        true
    }

    fn disarm(&self) -> bool {
        let _run = self.run.lock().unwrap();
        let was_armed = self.armed.swap(false, Ordering::AcqRel);
        self.hooked.store(false, Ordering::Release);
        self.waiting.store(false, Ordering::Release);
        let mut hints = self.display.lock().unwrap();
        hints.key = None;
        hints.codex_title = None;
        was_armed
    }

    pub fn is_current_run(&self, run: u64) -> bool {
        let current = self.run.lock().unwrap();
        *current == run && self.is_armed()
    }

    /// Records a structured hook and returns the legacy transitions it implies.
    pub fn apply_hook(&self, agent: &str, intent: HookIntent) -> (Vec<Transition>, Option<u64>) {
        let mut run = self.run.lock().unwrap();
        let mut out = Vec::new();
        // Tool and notification hooks can trail the process exit; only hooks
        // that mark real agent state may start an agent.
        let starts = matches!(
            intent,
            HookIntent::Start | HookIntent::Working | HookIntent::Attention | HookIntent::Finished
        );
        if !starts && !self.is_armed() {
            return (out, None);
        }
        if self.arm_run(&mut run) {
            out.push(Transition::Started {
                agent: agent.to_string(),
            });
        }
        self.hooked.store(true, Ordering::Release);
        match intent {
            HookIntent::Quiet | HookIntent::Activity => {}
            HookIntent::Start => {
                self.working.store(false, Ordering::Release);
                self.waiting.store(false, Ordering::Release);
            }
            HookIntent::Working => {
                self.waiting.store(false, Ordering::Release);
                if !self.working.swap(true, Ordering::AcqRel) {
                    out.push(Transition::Working);
                }
            }
            HookIntent::Attention => {
                self.working.store(false, Ordering::Release);
                if !self.waiting.swap(true, Ordering::AcqRel) {
                    out.push(Transition::Attention);
                }
            }
            HookIntent::Finished => {
                self.working.store(false, Ordering::Release);
                self.waiting.store(true, Ordering::Release);
                out.push(Transition::Finished);
            }
        }
        (out, Some(*run))
    }
}

struct NotificationLimiter {
    window_start: Option<Instant>,
    count: u8,
    last: Option<(Instant, TerminalNotification)>,
}

impl NotificationLimiter {
    fn new() -> Self {
        Self {
            window_start: None,
            count: 0,
            last: None,
        }
    }

    fn allow(&mut self, now: Instant, notification: &TerminalNotification) -> bool {
        if let Some((at, previous)) = &self.last {
            if previous == notification && now.saturating_duration_since(*at) < NOTIFY_DUPLICATE {
                return false;
            }
        }
        let fresh = self
            .window_start
            .is_none_or(|start| now.saturating_duration_since(start) >= NOTIFY_WINDOW);
        if fresh {
            self.window_start = Some(now);
            self.count = 0;
        }
        if self.count >= NOTIFY_BURST {
            return false;
        }
        self.count += 1;
        self.last = Some((now, notification.clone()));
        true
    }
}

#[derive(Default)]
struct KittyPending {
    id: Option<String>,
    title: String,
    body: String,
}

pub struct AgentDetector {
    agents: Vec<String>,
    state: State,
    osc: Vec<u8>,
    link: Arc<AgentLink>,
    status: Status,
    codex: bool,
    codex_status: CodexStatus,
    /// When generic attention was last emitted; consulted only while armed.
    last_attention: Option<Instant>,
    limiter: NotificationLimiter,
    kitty: KittyPending,
    titles: title::Titles,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) cwd: super::cwd::Tracker,
    pub(super) foreground_codex: Box<dyn Fn() -> Option<u32> + Send>,
    pending_title: Option<(u32, String)>,
    clock: fn() -> Instant,
}

impl AgentDetector {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_link(AgentLink::new())
    }

    pub fn with_link(link: Arc<AgentLink>) -> Self {
        Self::with_clock(
            DEFAULT_AGENTS.iter().map(|s| s.to_string()).collect(),
            link,
            Instant::now,
        )
    }

    fn with_clock(agents: Vec<String>, link: Arc<AgentLink>, clock: fn() -> Instant) -> Self {
        Self {
            agents,
            state: State::Ground,
            osc: Vec::new(),
            link,
            status: Status::Working,
            codex: false,
            codex_status: CodexStatus::Unknown,
            last_attention: None,
            limiter: NotificationLimiter::new(),
            kitty: KittyPending::default(),
            titles: title::Titles::default(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            cwd: Default::default(),
            foreground_codex: Box::new(|| None),
            pending_title: None,
            clock,
        }
    }

    pub fn set_cwd(&mut self, cwd: &str) {
        self.titles.set_cwd(cwd);
        self.link.display.lock().unwrap().cwd = Some(cwd.to_owned());
    }

    /// Feed a chunk of raw PTY output. Agent transitions come only from OSC
    /// sequences (`133` prompt boundaries, hook markers, notifications), never
    /// from raw output, so a TUI agent that repaints continuously never flaps
    /// working/waiting. A bare BEL is reported as a terminal notification.
    pub fn process<F: FnMut(Signal)>(&mut self, input: &[u8], mut emit: F) {
        let mut i = 0;
        while i < input.len() {
            match self.state {
                State::Ground => {
                    // Output without an escape or bell is never interesting.
                    let Some(at) = memchr2(ESC, BEL, &input[i..]) else {
                        return;
                    };
                    i += at + 1;
                    if input[i - 1] == BEL {
                        self.bell(&mut emit);
                    } else {
                        self.state = State::Esc;
                    }
                }
                State::Esc => {
                    let b = input[i];
                    i += 1;
                    match b {
                        OSC_INTRO => {
                            self.state = State::Osc;
                            self.osc.clear();
                        }
                        b'[' => self.state = State::Csi,
                        ESC => {}
                        _ => self.state = State::Ground,
                    }
                }
                State::Csi | State::PrivateMode(_) => {
                    let byte = input[i];
                    i += 1;
                    self.state = match (self.state, byte) {
                        (_, ESC) => State::Esc,
                        (State::Csi, b'?') => State::PrivateMode(0),
                        (State::PrivateMode(n), b'0'..=b'9') if n < 1000 => {
                            State::PrivateMode(n * 10 + u16::from(byte - b'0'))
                        }
                        (State::PrivateMode(n), b'h' | b'l') => {
                            let was_ui = self.titles.in_ui();
                            self.titles.mode(n, byte == b'h');
                            if was_ui && !self.titles.in_ui() {
                                self.pending_title = None;
                                if self.codex {
                                    self.link.set_codex_title(None);
                                }
                            }
                            State::Ground
                        }
                        _ => {
                            if byte == BEL {
                                self.bell(&mut emit);
                            }
                            State::Ground
                        }
                    };
                }
                State::Osc => {
                    // The body runs to BEL or ESC; copy it as one run.
                    let rest = &input[i..];
                    let end = memchr2(BEL, ESC, rest).unwrap_or(rest.len());
                    let room = OSC_MAX - self.osc.len();
                    if end > room {
                        // Oversized: drop it and resume plain scanning after
                        // the byte that overflowed.
                        self.osc.extend_from_slice(&rest[..room]);
                        if self.osc.starts_with(b"0;") || self.osc.starts_with(b"2;") {
                            self.pending_title = None;
                            self.link.set_codex_title(None);
                        }
                        self.osc.clear();
                        self.state = State::Ground;
                        i += room + 1;
                        continue;
                    }
                    self.osc.extend_from_slice(&rest[..end]);
                    i += end;
                    match rest.get(end) {
                        Some(&BEL) => {
                            i += 1;
                            self.finish_osc(&mut emit);
                            self.state = State::Ground;
                        }
                        Some(_) => {
                            i += 1;
                            self.state = State::OscEsc;
                        }
                        None => {}
                    }
                }
                State::OscEsc => {
                    let b = input[i];
                    i += 1;
                    match b {
                        ST_FINAL => {
                            self.finish_osc(&mut emit);
                            self.state = State::Ground;
                        }
                        ESC => {}
                        _ => {
                            self.osc.clear();
                            self.state = State::Ground;
                        }
                    }
                }
            }
        }
    }

    /// Called when the underlying PTY closes. Reports the agent as exited so the
    /// UI doesn't leave a stale entry if the shell died mid-command.
    pub fn finish<F: FnMut(Signal)>(&mut self, mut emit: F) {
        if self.disarm() {
            emit(Signal::Transition(Transition::Exited));
        }
    }

    fn disarm(&mut self) -> bool {
        self.codex = false;
        self.codex_status = CodexStatus::Unknown;
        self.status = Status::Working;
        self.last_attention = None;
        self.titles.clear();
        self.pending_title = None;
        self.link.disarm()
    }

    fn note_attention(&mut self) {
        self.last_attention = Some((self.clock)());
    }

    fn finish_osc<F: FnMut(Signal)>(&mut self, emit: &mut F) {
        let body = std::mem::take(&mut self.osc);
        let (ps, pt) = match body.iter().position(|&c| c == b';') {
            Some(i) => (&body[..i], &body[i + 1..]),
            None => (&body[..], &body[0..0]),
        };
        match ps {
            b"0" | b"2" => {
                let armed = self.link.is_armed();
                if self.codex || !armed {
                    let exact = self
                        .titles
                        .codex_name(pt)
                        .and_then(|name| Some(((self.foreground_codex)()?, name.to_owned())));
                    if armed {
                        self.link.set_codex_title(exact);
                    } else {
                        // The native title can precede the first OSC 7501.
                        self.pending_title = exact;
                    }
                }
                if !armed {
                    self.osc = body;
                    return;
                }
                let normalized = self
                    .codex
                    .then(|| self.titles.codex_name(pt).map(str::to_owned))
                    .flatten();
                let display = normalized.as_deref().map(str::as_bytes).unwrap_or(pt);
                let hooked = self.link.is_hooked();
                if self.codex && !hooked && self.titles.reset_to_folder(pt) {
                    self.link.display.lock().unwrap().key = None;
                    emit(Signal::Title(String::new()));
                } else if let Some(title) = self.titles.changed(
                    display,
                    hooked || self.codex && self.status == Status::Waiting,
                ) {
                    emit(Signal::Title(title));
                }
            }
            b"7" => {
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                if self.cwd.prompt(pt) {
                    self.titles.osc7(pt);
                }
                #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                self.titles.osc7(pt);
            }
            b"133" => self.handle_osc133(pt, emit),
            // OSC 9;4 is taskbar progress and 9;<n>; are ConEmu commands.
            b"9" if !is_conemu_command(pt) => {
                let notification = notification(NotificationKind::Osc9, None, pt);
                self.generic_notification(notification, emit);
            }
            b"99" => {
                let notification = self.handle_osc99(pt);
                self.generic_notification(notification, emit);
            }
            b"777" => self.handle_osc777(pt, emit),
            b"7501" => self.codex_status(pt, emit),
            _ => {}
        }
        self.osc = body;
    }

    // Display evidence only. A PTY can print arbitrary bytes, including ids.
    fn codex_status<F: FnMut(Signal)>(&mut self, pt: &[u8], emit: &mut F) {
        if self.link.is_hooked() || (self.link.is_armed() && !self.codex) {
            return;
        }
        let mut fields = pt.split(|b| *b == b':');
        let Some(state) = fields.next() else { return };
        if fields.next() != Some(b"app=codex".as_slice()) {
            return;
        }
        let transition = match state {
            b"state=idle" => Transition::Idle,
            b"state=working" => Transition::Working,
            // Codex 0.179 holds the final state until the next interaction.
            // A repeated final frame or a new pane's history isn't another turn.
            b"state=done" if self.codex_status == CodexStatus::Active => Transition::CodexDone,
            b"state=error" if self.codex_status == CodexStatus::Active => Transition::Error,
            b"state=blocked" if fields.any(|f| f == b"kind=permission") => Transition::Approval,
            b"state=blocked" => Transition::Attention,
            _ => return,
        };
        let pending = self
            .pending_title
            .take()
            .filter(|(pid, _)| !self.link.is_armed() && (self.foreground_codex)() == Some(*pid));
        self.ensure_armed("codex", emit);
        self.codex_status = if matches!(
            transition,
            Transition::Working | Transition::Approval | Transition::Attention
        ) {
            CodexStatus::Active
        } else {
            CodexStatus::Quiet
        };
        if let Some((pid, name)) = pending {
            self.link.set_codex_title(Some((pid, name.clone())));
            if let Some(title) = self.titles.changed(name.as_bytes(), false) {
                emit(Signal::Title(title));
            }
        }
        self.status = if transition == Transition::Working {
            Status::Working
        } else {
            Status::Waiting
        };
        emit(Signal::Transition(transition));
    }

    fn handle_osc777<F: FnMut(Signal)>(&mut self, pt: &[u8], emit: &mut F) {
        if let Some(tail) = pt.strip_prefix(TERAX_MARKER) {
            // PTY output is untrusted: only self-arm for known agents.
            let (agent, event) = match tail.iter().position(|&c| c == b';') {
                Some(i) => {
                    let Ok(name) = std::str::from_utf8(&tail[..i]) else {
                        return;
                    };
                    if !self.agents.iter().any(|a| a == name) {
                        return;
                    }
                    (name, &tail[i + 1..])
                }
                None => ("claude", tail),
            };
            if self.link.is_hooked() || self.codex_status != CodexStatus::Unknown {
                return;
            }
            // Self-arms when no shell preexec fired (bash, Windows, tmux).
            match event {
                b"working" => {
                    self.ensure_armed(agent, emit);
                    self.set_working(emit);
                }
                b"attention" => {
                    self.ensure_armed(agent, emit);
                    self.status = Status::Waiting;
                    self.note_attention();
                    emit(Signal::Transition(Transition::Attention));
                }
                b"finished" => {
                    self.ensure_armed(agent, emit);
                    self.status = Status::Waiting;
                    self.note_attention();
                    emit(Signal::Transition(Transition::Finished));
                }
                _ => {}
            }
            return;
        }
        let notification = pt.strip_prefix(b"notify;").and_then(|rest| {
            let (title, body) = match rest.iter().position(|&c| c == b';') {
                Some(i) => (&rest[..i], &rest[i + 1..]),
                None => (&rest[0..0], rest),
            };
            notification(NotificationKind::Osc777, Some(title), body)
        });
        self.generic_notification(notification, emit);
    }

    pub(super) fn start_bound(&mut self, signal: &impl Fn(Transition)) {
        let key = self.link.display.lock().unwrap().key.clone();
        if let Some((provider, _)) = key.as_deref().and_then(|k| k.split_once(':')) {
            self.ensure_armed(provider, &mut |event| {
                if let Signal::Transition(t) = event {
                    signal(t);
                }
            });
        }
    }

    fn handle_osc133<F: FnMut(Signal)>(&mut self, pt: &[u8], emit: &mut F) {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        self.cwd.marker(pt);
        self.pending_title = None;
        match pt.first() {
            Some(b'C') => {
                self.titles.preexec();
                if self.link.is_armed() {
                    self.link.set_codex_title(None);
                    return;
                }
                let cmd = pt.strip_prefix(b"C;").unwrap_or(b"");
                if let Some(agent) = self.match_agent(cmd) {
                    self.link.display.lock().unwrap().key = resume_key(cmd);
                    self.ensure_armed(&agent, emit);
                }
            }
            Some(b'D') if self.link.is_armed() => {
                self.disarm();
                emit(Signal::Transition(Transition::Exited));
            }
            _ => {}
        }
    }

    fn ensure_armed<F: FnMut(Signal)>(&mut self, agent: &str, emit: &mut F) {
        if self.link.arm() {
            self.codex = agent == "codex";
            self.status = Status::Working;
            self.last_attention = None;
            emit(Signal::Transition(Transition::Started {
                agent: agent.to_string(),
            }));
        }
    }

    fn set_working<F: FnMut(Signal)>(&mut self, emit: &mut F) {
        // The OSC attention latch starts clear. Only an explicit marker
        // establishes work, even if there was no intervening attention.
        let first = !self.link.working.swap(true, Ordering::AcqRel);
        if first || self.status != Status::Working {
            self.status = Status::Working;
            emit(Signal::Transition(Transition::Working));
        }
    }

    /// An OSC notification means attention while an agent runs and a plain
    /// terminal notification otherwise. A hooked agent already reports its own
    /// state, so its OSC notifications are redundant.
    fn generic_notification<F: FnMut(Signal)>(
        &mut self,
        notification: Option<TerminalNotification>,
        emit: &mut F,
    ) {
        if self.link.is_armed() {
            self.generic_attention(emit);
        } else if let Some(notification) = notification {
            self.notify(notification, emit);
        }
    }

    fn bell<F: FnMut(Signal)>(&mut self, emit: &mut F) {
        // A running agent has its own entry; its bell is not a second notification.
        if self.link.is_armed() {
            return;
        }
        let bell = TerminalNotification {
            kind: NotificationKind::Bell,
            title: None,
            body: String::new(),
        };
        self.notify(bell, emit);
    }

    fn notify<F: FnMut(Signal)>(&mut self, notification: TerminalNotification, emit: &mut F) {
        if self.limiter.allow((self.clock)(), &notification) {
            emit(Signal::Notification(notification));
        }
    }

    /// Emits on the transition into `Waiting`. While already waiting, a repeat
    /// is the same moment of attention unless enough time has passed for it to
    /// plausibly be the next turn (agents without hooks never report
    /// `working`, so the status alone cannot tell the two apart).
    fn generic_attention<F: FnMut(Signal)>(&mut self, emit: &mut F) {
        if !self.link.is_armed()
            || self.link.is_hooked()
            || self.codex_status != CodexStatus::Unknown
        {
            return;
        }
        let now = (self.clock)();
        let repeat = self.status == Status::Waiting
            && self
                .last_attention
                .is_some_and(|last| now.saturating_duration_since(last) < ATTENTION_REPEAT);
        if repeat {
            return;
        }
        self.status = Status::Waiting;
        self.last_attention = Some(now);
        emit(Signal::Transition(Transition::Attention));
    }

    /// Kitty notification protocol: `99;<metadata>;<payload>`, possibly sent
    /// in chunks that share an `i=` id until a chunk with `d=1` (the default).
    fn handle_osc99(&mut self, pt: &[u8]) -> Option<TerminalNotification> {
        let (meta, payload) = match pt.iter().position(|&c| c == b';') {
            Some(i) => (&pt[..i], &pt[i + 1..]),
            None => (pt, &pt[0..0]),
        };
        let meta = std::str::from_utf8(meta).ok()?;
        let part = kitty_field(meta, "p").unwrap_or("title");
        if part != "title" && part != "body" {
            return None;
        }
        let id = kitty_field(meta, "i").map(str::to_string);
        let done = kitty_field(meta, "d") != Some("0");
        let bytes = if kitty_field(meta, "e") == Some("1") {
            decode_base64(payload)?
        } else {
            payload.to_vec()
        };
        let text = String::from_utf8_lossy(&bytes);
        if self.kitty.id != id {
            self.kitty = KittyPending {
                id,
                ..KittyPending::default()
            };
        }
        let target = if part == "body" {
            &mut self.kitty.body
        } else {
            &mut self.kitty.title
        };
        if target.len() < MAX_NOTIFY_BODY {
            target.push_str(&text);
        }
        if !done {
            return None;
        }
        let KittyPending { title, body, .. } = std::mem::take(&mut self.kitty);
        notification(
            NotificationKind::Osc99,
            Some(title.as_bytes()),
            body.as_bytes(),
        )
    }

    fn match_agent(&self, cmd: &[u8]) -> Option<String> {
        let cmd = std::str::from_utf8(cmd).ok()?;
        for token in cmd.split_whitespace() {
            let token = token.trim_matches(['"', '\'']);
            if token.is_empty() || token.starts_with('-') {
                continue;
            }
            let base = token.rsplit(['/', '\\']).next().unwrap_or(token);
            let base = strip_launcher_extension(base).to_ascii_lowercase();
            if let Some(agent) = self.agents.iter().find(|a| {
                base.strip_prefix(a.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            }) {
                return Some(agent.clone());
            }
        }
        None
    }
}

// Accept an exact local resume command only. A fork argument is the
// source thread, and a name, prefix or picker is not a session id.
fn resume_key(cmd: &[u8]) -> Option<String> {
    if cmd.len() >= 256 {
        return None;
    }
    let text = std::str::from_utf8(cmd).ok()?;
    let mut args = text.split_whitespace();
    let program = args.next()?.rsplit(['/', '\\']).next()?;
    let provider = strip_launcher_extension(program);
    let mut action = args.next()?;
    if provider == "codex" {
        let mut transport = false;
        let mut no_alt_screen = false;
        while action != "resume" {
            match action {
                "--no-alt-screen" if !no_alt_screen => no_alt_screen = true,
                "--no-daemon" if !transport => transport = true,
                "--remote" if !transport && args.next()? == "unix://" => transport = true,
                _ => return None,
            }
            action = args.next()?;
        }
    }
    if !matches!(
        (provider, action),
        ("codex", "resume") | ("claude", "--resume" | "-r" | "--session-id")
    ) {
        return None;
    }
    let id = args.next()?;
    if !terax_orchestrator::valid_thread_id(id) || args.next().is_some() {
        return None;
    }
    Some(format!("{provider}:{id}"))
}

fn strip_launcher_extension(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for extension in LAUNCHER_EXTENSIONS {
        if lower.ends_with(extension) {
            return &name[..name.len() - extension.len()];
        }
    }
    name
}

fn is_conemu_command(pt: &[u8]) -> bool {
    let digits = pt.iter().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && (digits == pt.len() || pt[digits] == b';')
}

fn notification(
    kind: NotificationKind,
    title: Option<&[u8]>,
    body: &[u8],
) -> Option<TerminalNotification> {
    let text = |bytes: &[u8], max: usize| clean_text(&String::from_utf8_lossy(bytes), max);
    let title = title.and_then(|title| text(title, MAX_NOTIFY_TITLE));
    let body = text(body, MAX_NOTIFY_BODY);
    match (title, body) {
        (None, None) => None,
        (Some(only), None) => Some(TerminalNotification {
            kind,
            title: None,
            body: only,
        }),
        (title, Some(body)) => Some(TerminalNotification { kind, title, body }),
    }
}

fn kitty_field<'a>(meta: &'a str, key: &str) -> Option<&'a str> {
    meta.split(':')
        .filter_map(|field| field.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut bits = 0u32;
    let mut count = 0u8;
    for &byte in input {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' => continue,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 1;
        if count == 4 {
            out.extend_from_slice(&[(bits >> 16) as u8, (bits >> 8) as u8, bits as u8]);
            bits = 0;
            count = 0;
        }
    }
    match count {
        0 => {}
        2 => out.push((bits >> 4) as u8),
        3 => out.extend_from_slice(&[(bits >> 10) as u8, (bits >> 2) as u8]),
        _ => return None,
    }
    Some(out)
}
#[cfg(test)]
#[path = "tests/agent_detect.rs"]
mod tests;

#[cfg(test)]
#[test]
fn delayed_hook_is_invalidated_by_exit_and_stays_invalid_after_restart() {
    let link = AgentLink::new();
    let (_, old) = link.apply_hook("claude", HookIntent::Finished);
    let old = old.unwrap();
    assert!(link.is_current_run(old));
    assert!(link.disarm());
    assert!(!link.is_current_run(old));
    let (_, new) = link.apply_hook("claude", HookIntent::Finished);
    assert!(link.is_current_run(new.unwrap()));
    assert!(!link.is_current_run(old));
}
