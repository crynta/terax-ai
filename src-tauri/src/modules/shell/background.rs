use std::io::Read;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;

use super::ringbuffer::BoundedRingBuffer;
use crate::modules::proc::group::ProcessGroup;
use crate::modules::workspace::{resolve_path, WorkspaceEnv};

const RING_CAP: usize = 4 * 1024 * 1024;
const THREAD_STACK: usize = 128 * 1024;

fn spawn_thread(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), String> {
    thread::Builder::new()
        .name(name.into())
        .stack_size(THREAD_STACK)
        .spawn(work)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn pump(mut pipe: impl Read, buffer: &Mutex<BoundedRingBuffer>) {
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => buffer.lock().unwrap().push(&buf[..n]),
        }
    }
}

enum JobEvent {
    PipeDrained,
    Stop,
}

pub struct BackgroundProc {
    pub command: String,
    pub cwd: Option<String>,
    pub started_at_ms: u64,
    group: Arc<ProcessGroup>,
    events: mpsc::Sender<JobEvent>,
    stop_requested: AtomicBool,
    buffer: Arc<Mutex<BoundedRingBuffer>>,
    pub exited: AtomicBool,
    pub exit_code: AtomicI32,
    pub exit_unknown: AtomicBool,
}

#[derive(Serialize, specta::Type)]
pub struct BackgroundLogResponse {
    pub bytes: String,
    pub next_offset: u64,
    pub dropped: u64,
    pub exited: bool,
    pub exit_code: Option<i32>,
}

#[derive(Serialize, specta::Type)]
pub struct BackgroundProcInfo {
    pub handle: u32,
    pub command: String,
    pub cwd: Option<String>,
    pub started_at_ms: u64,
    pub exited: bool,
    pub exit_code: Option<i32>,
}

impl BackgroundProc {
    pub fn read_logs(&self, since: u64) -> BackgroundLogResponse {
        let (bytes, next_offset, dropped) = self.buffer.lock().unwrap().read_from(since);
        let exited = self.exited.load(Ordering::Acquire);
        let exit_code = if exited && !self.exit_unknown.load(Ordering::Acquire) {
            Some(self.exit_code.load(Ordering::Acquire))
        } else {
            None
        };
        BackgroundLogResponse {
            bytes: String::from_utf8_lossy(&bytes).into_owned(),
            next_offset,
            dropped,
            exited,
            exit_code,
        }
    }

    pub fn kill(&self) {
        if !self.stop_requested.swap(true, Ordering::AcqRel) {
            self.group.kill();
            let _ = self.events.send(JobEvent::Stop);
        }
    }

    pub fn info(&self, handle: u32) -> BackgroundProcInfo {
        let exited = self.exited.load(Ordering::Acquire);
        let exit_code = if exited && !self.exit_unknown.load(Ordering::Acquire) {
            Some(self.exit_code.load(Ordering::Acquire))
        } else {
            None
        };
        BackgroundProcInfo {
            handle,
            command: self.command.clone(),
            cwd: self.cwd.clone(),
            started_at_ms: self.started_at_ms,
            exited,
            exit_code,
        }
    }
}

impl Drop for BackgroundProc {
    fn drop(&mut self) {
        self.kill();
    }
}

pub fn spawn(
    command: String,
    cwd: Option<String>,
    workspace: WorkspaceEnv,
) -> Result<Arc<BackgroundProc>, String> {
    let trimmed = command.trim().to_string();
    if trimmed.is_empty() {
        return Err("empty command".into());
    }
    if let Some(ref dir) = cwd {
        if !resolve_path(dir, &workspace).is_dir() {
            return Err(format!("cwd is not a directory: {dir}"));
        }
    }

    let mut cmd = super::build_oneshot_command(&trimmed, &workspace, cwd.as_deref())?;
    if let (WorkspaceEnv::Local, Some(ref dir)) = (&workspace, &cwd) {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::modules::proc::hide_console(&mut cmd);

    let group = Arc::new(ProcessGroup::spawn(&mut cmd).map_err(|e| e.to_string())?);
    let fail = |error: String| {
        let _ = group.finish();
        error
    };
    let stdout_pipe = group
        .child
        .take_stdout()
        .ok_or_else(|| fail("no stdout pipe".into()))?;
    let stderr_pipe = group
        .child
        .take_stderr()
        .ok_or_else(|| fail("no stderr pipe".into()))?;

    let started_at_ms = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let (events, received) = mpsc::channel();
    let proc = Arc::new(BackgroundProc {
        command: trimmed,
        cwd,
        started_at_ms,
        group: Arc::clone(&group),
        events: events.clone(),
        stop_requested: AtomicBool::new(false),
        buffer: Arc::new(Mutex::new(BoundedRingBuffer::new(RING_CAP))),
        exited: AtomicBool::new(false),
        exit_code: AtomicI32::new(0),
        exit_unknown: AtomicBool::new(false),
    });

    for (name, pipe) in [
        (
            "terax-bg-out",
            Box::new(stdout_pipe) as Box<dyn Read + Send>,
        ),
        (
            "terax-bg-err",
            Box::new(stderr_pipe) as Box<dyn Read + Send>,
        ),
    ] {
        let buffer = proc.buffer.clone();
        let events = events.clone();
        spawn_thread(name, move || {
            pump(pipe, &buffer);
            let _ = events.send(JobEvent::PipeDrained);
        })
        .map_err(fail)?;
    }
    drop(events);

    let weak = Arc::downgrade(&proc);
    let waiter_group = Arc::clone(&group);
    spawn_thread("terax-bg-wait", move || {
        #[cfg(unix)]
        let root_exited = waiter_group.has_exited(true).map(|_| ());
        #[cfg(windows)]
        let root_exited = waiter_group.child.wait().map(|_| ());
        // A worker can continue to use the job's output after its shell exits.
        // Keep the group until both pumps finish, or an explicit stop ends it.
        let mut drained = 0;
        if root_exited.is_ok() {
            while drained < 2 {
                match received.recv() {
                    Ok(JobEvent::PipeDrained) => drained += 1,
                    Ok(JobEvent::Stop) | Err(_) => break,
                }
            }
        }
        let status = waiter_group.finish();
        // A detached child may still hold a pipe after a stop. Reap the root
        // before waiting for the last logs, and bound the wait in that case.
        let deadline = Instant::now() + Duration::from_millis(500);
        while drained < 2 {
            match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(JobEvent::PipeDrained) => drained += 1,
                Ok(JobEvent::Stop) => {}
                Err(_) => break,
            }
        }
        if let Some(proc) = weak.upgrade() {
            match status.ok().and_then(|status| status.code()) {
                Some(code) => proc.exit_code.store(code, Ordering::Release),
                None => proc.exit_unknown.store(true, Ordering::Release),
            }
            proc.exited.store(true, Ordering::Release);
        }
    })
    .map_err(fail)?;

    Ok(proc)
}

#[cfg(all(test, unix))]
#[path = "tests/background.rs"]
mod background_tests;
