#[cfg(any(target_os = "macos", test))]
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Weak;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::{agent_detect::AgentDetector, session::Session, PtyState};
use crate::modules::{state_stream::StateStream, workspace_state::WorkspaceService};

const SETTLE: Duration = Duration::from_millis(100);
const INTERVAL: Duration = Duration::from_millis(500);

type Replace = dyn Fn(Option<&str>, &str) -> bool + Send + Sync;

pub(super) struct Pane {
    pub service: WorkspaceService,
    pub leaf: u32,
    pub replace: Box<Replace>,
    pub overriding: AtomicBool,
}

impl Pane {
    pub fn new(app: &AppHandle, id: u32, leaf: u32) -> Self {
        let service = app.state::<WorkspaceService>().inner().clone();
        let app = app.clone();
        Self {
            service,
            leaf,
            overriding: AtomicBool::new(false),
            replace: Box::new(move |expected, cwd| {
                app.state::<WorkspaceService>().replace_folder(
                    &app.state::<StateStream>(),
                    leaf,
                    expected,
                    cwd,
                    || app.state::<PtyState>().live_pane(leaf, |pty, _| pty == id),
                )
            }),
        }
    }
}

impl PtyState {
    fn live_pane(&self, leaf: u32, accept: impl FnOnce(u32, &Pane) -> bool) -> bool {
        let sessions = self.sessions.read().unwrap();
        Self::latest_pane(&sessions, leaf, Some("main")).is_some_and(|(id, session)| {
            !session.queue_closed() && session.cwd.get().is_some_and(|pane| accept(id, pane))
        })
    }

    // Reattaching a Ghostty view replays its cached prompt even during a command.
    pub(crate) fn following_folder(&self, leaf: u32) -> bool {
        self.live_pane(leaf, |_, pane| pane.overriding.load(Ordering::Acquire))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Leader {
    pid: i32,
    start: u64,
}

fn stable_leader(
    previous: Option<(Leader, Instant)>,
    observed: Option<Leader>,
    now: Instant,
) -> Option<Leader> {
    let (previous, since) = previous?;
    observed.filter(|job| *job == previous && now >= since + INTERVAL)
}

fn leader(session: &Session) -> Option<Leader> {
    let pid = session.foreground_pid()?;
    if pid <= 1 || session.shell_pid == 0 || pid as u32 == session.shell_pid {
        return None;
    }
    Some(Leader {
        pid,
        start: start(pid)?,
    })
}

#[cfg(target_os = "macos")]
fn start(pid: i32) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of_val(&info) as i32;
    // libproc fills one fixed-size record on success.
    let bsd = unsafe {
        if libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
        {
            return None;
        }
        info.assume_init()
    };
    (bsd.pbi_pgid == pid as u32 && bsd.pbi_uid == unsafe { libc::geteuid() })
        .then_some(bsd.pbi_start_tvsec * 1_000_000 + bsd.pbi_start_tvusec)
}

#[cfg(target_os = "linux")]
fn start(pid: i32) -> Option<u64> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    stat_start(&stat, pid)
}

#[cfg(any(target_os = "linux", test))]
fn stat_start(stat: &[u8], pid: i32) -> Option<u64> {
    // Field 2 (comm) can contain spaces, ')' and non-UTF-8 bytes.
    let rest = &stat[stat.iter().rposition(|b| *b == b')')? + 1..];
    let mut fields = std::str::from_utf8(rest).ok()?.split_ascii_whitespace();
    if fields.nth(2)?.parse::<i32>().ok()? != pid {
        return None;
    }
    fields.nth(16)?.parse().ok()
}

#[cfg(target_os = "macos")]
fn directory(pid: i32, current: Option<&str>) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = std::mem::size_of_val(&info) as i32;
    // The path is a bounded array, and a short result is not a record.
    let dir = unsafe {
        if libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
        {
            return None;
        }
        info.assume_init().pvi_cdir
    };
    let bytes = dir.vip_path.as_flattened();
    let bytes = &bytes[..bytes.iter().position(|&b| b == 0)?];
    let path = PathBuf::from(std::ffi::OsString::from_vec(
        bytes.iter().map(|&b| b as u8).collect(),
    ));
    let stat = dir.vip_vi.vi_stat;
    changed_directory(path, current, stat.vst_dev as u64, stat.vst_ino)
}

#[cfg(target_os = "linux")]
fn directory(pid: i32, current: Option<&str>) -> Option<String> {
    let link = format!("/proc/{pid}/cwd");
    let path = std::fs::read_link(&link).ok()?;
    let stat = std::fs::metadata(link).ok()?;
    changed_directory(path, current, stat.dev(), stat.ino())
}

fn changed_directory(path: PathBuf, current: Option<&str>, dev: u64, ino: u64) -> Option<String> {
    let path = candidate_path(path, current)?;
    let same = |m: &std::fs::Metadata| m.dev() == dev && m.ino() == ino;
    let metadata = std::fs::metadata(&path).ok()?;
    let shown = current.and_then(|p| std::fs::metadata(p).ok());
    if !metadata.is_dir() || !same(&metadata) || shown.as_ref().is_some_and(same) {
        return None;
    }
    Some(path)
}

fn candidate_path(path: PathBuf, current: Option<&str>) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let path = path.into_os_string().into_string().ok()?;
    (current != Some(&path)).then_some(path)
}

#[derive(Debug, PartialEq)]
enum Prompt {
    Boundary,
    Repeated,
    Changed,
}

#[derive(Default)]
pub(super) struct Tracker {
    pub deadline: Option<Instant>,
    candidate: Option<(Leader, Instant)>,
    activity: bool,
    at_prompt: bool,
    in_command: bool,
    reported: Option<Prompt>,
    // Ghostty suppresses an OSC 7 identical to the last prompt. Only restore
    // a folder previously held by the model, never a path supplied by output.
    restore: Option<(String, String)>,
}

impl Tracker {
    pub fn marker(&mut self, payload: &[u8]) {
        match payload.first() {
            Some(b'A' | b'D') => {
                self.in_command = false;
                self.at_prompt = true;
                if self.restore.is_some() {
                    self.reported.get_or_insert(Prompt::Boundary);
                }
            }
            Some(b'B') => {
                self.in_command = true;
                self.at_prompt = payload != b"B;terax_blocks=0";
            }
            Some(b'C') => {
                self.in_command = true;
                self.at_prompt = false;
            }
            _ => return,
        }
        self.deadline = None;
        self.candidate = None;
        self.activity = false;
    }

    pub fn prompt(&mut self, bytes: &[u8]) -> bool {
        if self.in_command {
            return false;
        }
        if let (Some((prior, _)), Some(uri)) = (&self.restore, bytes.strip_prefix(b"file://")) {
            if let Some(slash) = uri.iter().position(|&b| b == b'/') {
                let path = percent_encoding::percent_decode(&uri[slash..]);
                self.reported = Some(if path.eq(prior.bytes()) {
                    Prompt::Repeated
                } else {
                    Prompt::Changed
                });
            }
        }
        true
    }

    fn due(&mut self, now: Instant, output: bool) -> bool {
        if self.at_prompt {
            return false;
        }
        self.activity |= output;
        if output && self.deadline.is_none() {
            let earliest = self.candidate.map_or(now, |(_, at)| at + INTERVAL);
            self.deadline = Some((now + SETTLE).max(earliest));
        }
        self.deadline.is_some_and(|at| now >= at)
    }

    fn observe(&mut self, now: Instant, current: Option<Leader>) -> Option<Leader> {
        let active = std::mem::take(&mut self.activity);
        self.deadline = None;
        let stable = stable_leader(self.candidate, current, now);
        self.candidate = current.map(|job| (job, now));
        if active && current.is_some() && stable.is_none() {
            self.deadline = Some(now + INTERVAL);
        }
        stable
    }

    fn update(&mut self, session: &Session, pane: &Pane, expected: Leader) -> Option<String> {
        let current = pane.service.pane_folder(pane.leaf);
        let path = directory(expected.pid, current.as_deref())?;
        if leader(session) != Some(expected) {
            return None;
        }
        // A reattach can replay the last prompt as soon as the patch is visible.
        let following = pane.overriding.swap(true, Ordering::AcqRel);
        if !(pane.replace)(current.as_deref(), &path) {
            pane.overriding.store(following, Ordering::Release);
            return None;
        }
        if let Some((_, applied)) = &mut self.restore {
            applied.clone_from(&path);
        } else {
            self.restore = Some((current.unwrap_or_default(), path.clone()));
        }
        Some(path)
    }
}

impl AgentDetector {
    pub(super) fn follow_cwd(&mut self, weak: &Weak<Session>, output: bool) {
        let now = Instant::now();
        let due = self.cwd.due(now, output);
        if !due && self.cwd.reported.is_none() {
            return;
        }
        if due {
            self.cwd.deadline = None;
        }
        let Some(session) = weak.upgrade() else {
            return;
        };
        let Some(pane) = session.cwd.get() else {
            return;
        };
        if let Some(prompt) = self.cwd.reported.take() {
            pane.overriding.store(false, Ordering::Release);
            if prompt != Prompt::Boundary {
                let Some((prior, applied)) = self.cwd.restore.take() else {
                    return;
                };
                if prompt == Prompt::Repeated && (pane.replace)(Some(&applied), &prior) {
                    self.set_cwd(&prior);
                }
            }
        }
        if !due {
            return;
        }
        if let Some(stable) = self.cwd.observe(now, leader(&session)) {
            if let Some(cwd) = self.cwd.update(&session, pane, stable) {
                self.set_cwd(&cwd);
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/cwd.rs"]
mod tests;
