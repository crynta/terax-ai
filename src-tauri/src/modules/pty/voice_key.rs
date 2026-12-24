//! Holds the key of Claude's own voice down in a terminal, so that a person can
//! speak without holding it. Claude knows a held key only from quick repeats.
//! They come from a thread here, because WebKit slows the timers of a window
//! that nobody sees.
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};

use tauri::{AppHandle, State};
use tokio::sync::watch;

#[cfg(unix)]
use super::foreground;
use super::session::{drop_session, Session};
use super::PtyState;
use crate::modules::agent::{claude_voice, ClaudeVoice};

/// A fast keyboard repeats about every 30 ms and a slow one every 90 ms.
const REPEAT: Duration = Duration::from_millis(50);
/// Claude's own limit for one recording.
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// Claude takes the first presses out of the prompt when it starts to listen.
const WARMUP: Duration = Duration::from_secs(1);
pub(super) const PILE: u16 = 12;
/// A computer that slept must not begin to listen again when it wakes.
const SLEPT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum VoiceEnd {
    Stopped,
    /// The person typed into this terminal.
    Typed,
    /// Claude opened a permission or a question.
    Asked,
    /// The terminal or Claude is gone.
    Closed,
    /// The presses arrive as text, so Claude does not listen.
    Unheard,
    Limit,
    Slept,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VoiceStart {
    Listening,
    /// No Claude here. Terax listens itself.
    NotClaude,
    Note {
        text: String,
    },
}

/// What the rows of a terminal say about Claude.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Screen {
    pub asks: bool,
    /// Only empty cells before the cursor, as after many spaces.
    pub piled: bool,
}

/// A choice has its pointer on a numbered line with another one near it. The
/// last pointer counts: above it may be messages that look the same.
pub(super) fn asks(text: &str) -> bool {
    let number = |line: &str| {
        let line = line.trim_start();
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        (1..=2)
            .contains(&digits)
            .then(|| line[digits..].starts_with(". "))
            .filter(|dot| *dot)
            .and_then(|_| line[..digits].parse::<u8>().ok())
    };
    let lines: Vec<&str> = text.lines().collect();
    let Some((at, chosen)) = lines.iter().enumerate().rev().find_map(|(at, line)| {
        let rest = line.trim_start_matches([' ', '│']).strip_prefix('❯')?;
        Some((at, number(rest)))
    }) else {
        return false;
    };
    let Some(chosen) = chosen else {
        return false;
    };
    let near = at.saturating_sub(10)..(at + 11).min(lines.len());
    lines[near]
        .iter()
        .filter_map(|line| number(line.trim_start_matches([' ', '│'])))
        .any(|other| other.abs_diff(chosen) == 1)
}

struct Progress {
    end: Option<VoiceEnd>,
}

/// One key that is held down, or one recording that a tap began.
pub(super) struct Held {
    session: Weak<Session>,
    key: Vec<u8>,
    tap: bool,
    front: Option<u32>,
    asked: u32,
    armed: bool,
    /// Already so before the first press, which then says nothing.
    piled: bool,
    state: Mutex<Progress>,
    changed: Condvar,
    ended: watch::Sender<Option<VoiceEnd>>,
}

#[derive(Clone, Copy)]
struct Pace {
    repeat: Duration,
    longest: Duration,
}

impl Held {
    pub(super) fn end(&self, end: VoiceEnd) {
        let mut state = self.state.lock().unwrap();
        if state.end.is_some() {
            return;
        }
        state.end = Some(end);
        // The second tap. Everything else already ends the recording in Claude.
        if self.tap && matches!(end, VoiceEnd::Stopped | VoiceEnd::Limit) {
            if let Some(session) = self.session.upgrade() {
                session.press(&self.key);
                drop_session(session);
            }
        }
        drop(state);
        self.changed.notify_all();
        self.ended.send_replace(Some(end));
    }

    fn over(&self) -> bool {
        self.state.lock().unwrap().end.is_some()
    }

    /// Why the next press must not happen.
    fn check(&self, session: &Session, since: Duration) -> Option<VoiceEnd> {
        if !session.alive()
            || session.front() != self.front
            || (self.armed && !session.link.is_armed())
        {
            return Some(VoiceEnd::Closed);
        }
        if session.link.asked() != self.asked {
            return Some(VoiceEnd::Asked);
        }
        let screen = session.claude_screen()?;
        if screen.asks {
            return Some(VoiceEnd::Asked);
        }
        (!self.tap && since > WARMUP && screen.piled && !self.piled).then_some(VoiceEnd::Unheard)
    }

    /// False when it is over.
    fn press(&self, since: Duration, first: bool) -> bool {
        let Some(session) = self.session.upgrade() else {
            self.end(VoiceEnd::Closed);
            return false;
        };
        let mut end = self.check(&session, since);
        if end.is_none() && (first || !self.tap) {
            // Whoever ends it waits for this press or prevents it.
            let state = self.state.lock().unwrap();
            if state.end.is_none() && !session.press(&self.key) {
                end = Some(VoiceEnd::Closed);
            }
        }
        drop_session(session);
        if let Some(end) = end {
            self.end(end);
        }
        !self.over()
    }

    fn run(&self, pace: Pace) {
        let _awake = Awake::new();
        let start = Instant::now();
        let mut next = start;
        let mut clock = SystemTime::now();
        let mut first = true;
        loop {
            if start.elapsed() >= pace.longest {
                return self.end(VoiceEnd::Limit);
            }
            let before = std::mem::replace(&mut clock, SystemTime::now());
            if clock.duration_since(before).is_ok_and(|gap| gap > SLEPT) {
                return self.end(VoiceEnd::Slept);
            }
            if !self.press(start.elapsed(), first) {
                return;
            }
            first = false;
            next = (next + pace.repeat).max(Instant::now());
            let mut state = self.state.lock().unwrap();
            while state.end.is_none() {
                let Some(left) = next.checked_duration_since(Instant::now()) else {
                    break;
                };
                state = self.changed.wait_timeout(state, left).unwrap().0;
            }
            if state.end.is_some() {
                return;
            }
        }
    }
}

/// The one held key of the app.
#[derive(Default)]
pub(super) struct Voice(Mutex<Option<Arc<Held>>>);

impl Voice {
    fn start(
        &self,
        session: &Arc<Session>,
        key: Vec<u8>,
        tap: bool,
        pace: Pace,
    ) -> Result<Arc<Held>, String> {
        let mut current = self.0.lock().unwrap();
        if let Some(old) = current.take() {
            old.end(VoiceEnd::Stopped);
        }
        let held = Arc::new(Held {
            session: Arc::downgrade(session),
            key,
            tap,
            front: session.front(),
            asked: session.link.asked(),
            armed: session.link.is_armed(),
            piled: session.claude_screen().unwrap_or_default().piled,
            state: Mutex::new(Progress { end: None }),
            changed: Condvar::new(),
            ended: watch::Sender::new(None),
        });
        session.prompt_used();
        *session.held.lock().unwrap() = Some(held.clone());
        let run = held.clone();
        let started = std::thread::Builder::new()
            .name("terax-voice-key".into())
            .stack_size(256 * 1024)
            .spawn(move || run.run(pace));
        if let Err(error) = started {
            session.let_go(VoiceEnd::Closed);
            return Err(format!("could not hold the key: {error}"));
        }
        *current = Some(held.clone());
        Ok(held)
    }

    fn stop(&self) {
        let held = self.0.lock().unwrap().take();
        if let Some(held) = held {
            held.end(VoiceEnd::Stopped);
        }
    }
}

/// Without this macOS slows the thread down while another app is in front, and
/// Claude takes a long gap for a key that was let go.
struct Awake {
    #[cfg(target_os = "macos")]
    activity:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>,
}

impl Awake {
    #[cfg(target_os = "macos")]
    fn new() -> Self {
        use objc2_foundation::{ns_string, NSActivityOptions, NSProcessInfo};
        // SAFETY: it only changes how the system schedules the calling thread.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
        }
        Self {
            activity: NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical,
                ns_string!("Dictation"),
            ),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn new() -> Self {
        Self {}
    }
}

#[cfg(target_os = "macos")]
impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: the activity began in `new` and ends once.
        unsafe {
            objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.activity);
        }
    }
}

/// A multiplexer or a remote shell may show something else than Claude.
#[cfg(any(unix, test))]
fn is_claude(program: &str) -> bool {
    let name = program.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    // The native installer names the program after its version.
    matches!(name, "claude" | "node" | "bun")
        || name.split('.').count() == 3
            && name
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn claude_in_front(session: &Session) -> bool {
    #[cfg(unix)]
    {
        let name = session.front().and_then(foreground::program);
        name.is_some_and(|name| is_claude(&name))
    }
    // Windows knows no foreground program. There the agent state decides.
    #[cfg(not(unix))]
    session.link.is_armed()
}

fn note(text: &str) -> Result<VoiceStart, String> {
    Ok(VoiceStart::Note { text: text.into() })
}

/// Lets Claude listen in this terminal, when Claude is in front there.
#[tauri::command]
#[specta::specta]
pub async fn voice_key_start(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, PtyState>,
    id: u32,
) -> Result<VoiceStart, String> {
    let session = state.sessions.read().unwrap().get(&id).cloned();
    let Some(session) = session.filter(|s| s.owner.as_ref() == webview.label()) else {
        return Ok(VoiceStart::NotClaude);
    };
    let Some((folder, waits)) = crate::modules::agent_state::claude_in(&app, id) else {
        return Ok(VoiceStart::NotClaude);
    };
    let screen = session.claude_screen();
    // Without a hook or a screen Terax cannot see a question open.
    if !claude_in_front(&session) || (screen.is_none() && !session.link.is_hooked()) {
        return Ok(VoiceStart::NotClaude);
    }
    // The screen is newer than the last hook, where there is one.
    if screen.map_or(waits, |screen| screen.asks) {
        return note("Answer Claude first");
    }
    let voice =
        crate::modules::fs::blocking(move || claude_voice(folder.as_deref().map(Path::new)))
            .await?;
    match voice {
        ClaudeVoice::Off => note("Claude’s voice is off. Type /voice."),
        ClaudeVoice::Note(text) => Ok(VoiceStart::Note { text }),
        ClaudeVoice::Key { bytes, tap } => {
            let pace = Pace {
                repeat: REPEAT,
                longest: LONGEST,
            };
            state.voice.start(&session, bytes, tap, pace)?;
            Ok(VoiceStart::Listening)
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn voice_key_stop(state: State<'_, PtyState>) {
    state.voice.stop();
}

/// Answers when Claude no longer listens, and why.
#[tauri::command]
#[specta::specta]
pub async fn voice_key_ended(state: State<'_, PtyState>) -> Result<VoiceEnd, String> {
    let held = state.voice.0.lock().unwrap().clone();
    let Some(held) = held else {
        return Ok(VoiceEnd::Stopped);
    };
    let mut ended = held.ended.subscribe();
    let end = ended.wait_for(Option::is_some).await;
    end.map(|end| end.unwrap_or(VoiceEnd::Closed))
        .map_err(|error| error.to_string())
}

#[cfg(all(test, unix))]
#[path = "tests/voice_key.rs"]
mod tests;
