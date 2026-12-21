use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::sync::{watch, Semaphore};

use super::{GitError, ResolvedGitDirectory, Result};
use crate::modules::git::{plumbing::os_args, process};
use crate::modules::proc::capture;
use crate::modules::state_stream::StateStream;

pub(super) const WORKERS: usize = 4;
const MAX_REQUESTS: usize = 16;
const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(30);
const CANCELLED: &str = "Worktree inspection cancelled.";
static SLOTS: Semaphore = Semaphore::const_new(WORKERS);
type Key = (String, String);

#[derive(Default)]
struct Requests {
    running: HashMap<Key, Running>,
    cancelled: HashMap<String, EarlyCancellations>,
}

struct Running {
    stop: watch::Sender<bool>,
    #[cfg(test)]
    fixture: std::thread::ThreadId,
}

impl Requests {
    fn at_capacity(&self, _owner: &str) -> bool {
        #[cfg(not(test))]
        let count = self.running.len();
        // Cargo runs independent fixtures in one process. Count the fixture's
        // other windows and the same window's workers. Cancellation stays global.
        #[cfg(test)]
        let count = self
            .running
            .iter()
            .filter(|((window, _), entry)| {
                window == _owner || entry.fixture == std::thread::current().id()
            })
            .count();
        count >= MAX_REQUESTS
    }
}

#[derive(Default)]
struct EarlyCancellations {
    pending: HashMap<String, Instant>,
    saturated_until: Option<Instant>,
}

impl EarlyCancellations {
    fn record(&mut self, id: String) {
        let now = Instant::now();
        self.pending.retain(|_, until| *until > now);
        if self.pending.len() < MAX_REQUESTS * 4 || self.pending.contains_key(&id) {
            self.pending.insert(id, now + TIME_LIMIT);
        } else {
            self.saturated_until = Some(now + TIME_LIMIT);
        }
    }

    fn admit(&mut self, id: &str) -> Result<()> {
        let now = Instant::now();
        if self.pending.remove(id).is_some_and(|until| until > now) {
            return Err(GitError::Unsupported(CANCELLED));
        }
        if self.saturated_until.is_some_and(|until| until > now) {
            return Err(GitError::Unsupported(
                "Too many cancelled inspections. Retry in 30 seconds.",
            ));
        }
        Ok(())
    }
}

fn requests() -> &'static Mutex<Requests> {
    static REQUESTS: OnceLock<Mutex<Requests>> = OnceLock::new();
    REQUESTS.get_or_init(Mutex::default)
}

pub(super) struct Request {
    key: Key,
    pub job: Job,
}

#[derive(Clone)]
pub(super) struct Job {
    stop: watch::Receiver<bool>,
    deadline: Instant,
}

impl Request {
    pub fn admit(
        stream: &StateStream,
        owner: &str,
        token: &str,
        id: String,
    ) -> std::result::Result<Self, String> {
        stream
            .with_open_window(owner, token, || Self::start(owner, id))?
            .map_err(Into::into)
    }

    pub fn finish<T>(
        &self,
        stream: &StateStream,
        token: &str,
        value: T,
    ) -> std::result::Result<T, String> {
        stream.with_open_window(&self.key.0, token, || self.job.check())??;
        Ok(value)
    }

    pub fn start(owner: &str, id: String) -> Result<Self> {
        if id.is_empty() || id.len() > 64 {
            return Err(GitError::Unsupported("Use a short worktree request ID."));
        }
        let key = (owner.to_owned(), id);
        let mut active = requests().lock().unwrap();
        if let Some(early) = active.cancelled.get_mut(owner) {
            early.admit(&key.1)?;
        }
        if active.at_capacity(owner) || active.running.contains_key(&key) {
            return Err(GitError::Unsupported(
                "Finish or cancel the pending worktree request.",
            ));
        }
        let (send, stop) = watch::channel(false);
        active.running.insert(
            key.clone(),
            Running {
                stop: send,
                #[cfg(test)]
                fixture: std::thread::current().id(),
            },
        );
        Ok(Self {
            key,
            job: Job {
                stop,
                deadline: Instant::now() + TIME_LIMIT,
            },
        })
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        let mut active = requests().lock().unwrap();
        let Some(Running { stop, .. }) = active.running.get(&self.key) else {
            return;
        };
        if self.job.stop.same_channel(&stop.subscribe()) {
            stop.send_replace(true);
            active.running.remove(&self.key);
        }
    }
}

pub(super) fn cancel_current(stream: &StateStream, owner: &str, token: &str, id: &str) {
    let _ = stream.with_open_window(owner, token, || cancel(owner, Some(id)));
}

pub(super) fn cancel(owner: &str, id: Option<&str>) {
    let mut active = requests().lock().unwrap();
    let Some(id) = id else {
        active.cancelled.remove(owner);
        active.running.retain(|(window, _), Running { stop, .. }| {
            if window == owner {
                stop.send_replace(true);
                return false;
            }
            true
        });
        return;
    };
    if !id.is_empty() && id.len() <= 64 {
        let key = (owner.to_owned(), id.to_owned());
        if let Some(Running { stop, .. }) = active.running.get(&key) {
            stop.send_replace(true);
        } else {
            active.cancelled.entry(key.0).or_default().record(key.1);
        }
    }
}

impl Job {
    pub fn check(&self) -> Result<()> {
        if *self.stop.borrow() {
            return Err(GitError::Unsupported(CANCELLED));
        }
        if Instant::now() >= self.deadline {
            return Err(GitError::TimedOut("worktree inspection"));
        }
        Ok(())
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.check()?;
        let mut stop = self.stop.clone();
        let run = async {
            let permit = SLOTS.acquire().await.expect("static semaphore");
            let job = self.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _permit = permit;
                job.check()?;
                let result = work(&job);
                job.check()?;
                result
            })
            .await
            .map_err(|_| GitError::Unsupported("Could not finish worktree inspection."))?
        };
        tokio::select! {
            biased;
            _ = stop.wait_for(|cancelled| *cancelled) => Err(GitError::Unsupported(CANCELLED)),
            _ = tokio::time::sleep_until(self.deadline.into()) => Err(GitError::TimedOut("worktree inspection")),
            result = run => result,
        }
    }

    pub fn git(&self, repo: &ResolvedGitDirectory, args: &[&str]) -> Result<Vec<u8>> {
        self.with_input(repo, args, None)
    }

    pub fn with_input(
        &self,
        repo: &ResolvedGitDirectory,
        args: &[&str],
        input: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.check()?;
        let mut cmd =
            process::worktree_inspection_command(&repo.workspace, &repo.git_path, os_args(args))?;
        cmd.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        #[cfg(all(test, windows))]
        let _call = super::tests::commands::track(&repo.local_path);
        let result = capture::run_with_cancellation(
            &mut cmd,
            self.deadline.saturating_duration_since(Instant::now()),
            capture::Limits {
                stdout: OUTPUT_LIMIT,
                stderr: 16 * 1024,
                stop_on_stdout_cap: true,
            },
            input,
            Some(&|| *self.stop.borrow()),
        );
        self.check()?;
        let output = result.map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GitError::NotInstalled,
            _ => GitError::Unsupported("Cannot run Git in this checkout."),
        })?;
        if output.timed_out {
            return Err(GitError::TimedOut("worktree inspection"));
        }
        if output.stdout_truncated || output.stderr_truncated {
            return Err(GitError::Unsupported(
                "Git returned too much data to inspect this checkout.",
            ));
        }
        if args == super::history::CHECKOUT_CONFIG
            && output.exit_code == Some(1)
            && output.stdout.is_empty()
            && output.stderr.is_empty()
        {
            return Ok(Vec::new());
        }
        if output.exit_code == Some(129) && args == super::state::INDEX {
            return self.git(repo, &["ls-files", "-z", "--stage", "--abbrev=4"]);
        }
        if output.exit_code != Some(0) || !output.stderr.is_empty() {
            return Err(command_error(args, output.exit_code));
        }
        Ok(output.stdout)
    }
}

fn command_error(args: &[&str], code: Option<i32>) -> GitError {
    if code == Some(129) && args == ["worktree", "list", "--porcelain", "-z"] {
        return GitError::Unsupported("Use Git 2.36 or newer to inspect worktrees.");
    }
    GitError::Unsupported("Git could not inspect the checkout. Check its location and permissions.")
}

#[test]
fn parallel_fixtures_each_exercise_the_full_request_cap() {
    let held: Vec<_> = (0..MAX_REQUESTS)
        .map(|i| Request::start(&format!("cap-{i}"), "read".into()).unwrap())
        .collect();
    assert!(Request::start("over-cap", "read".into()).is_err());
    std::thread::spawn(|| {
        let _independent = Request::start("independent", "read".into()).unwrap();
    })
    .join()
    .unwrap();
    drop(held);
    Request::start("over-cap", "read".into()).unwrap();
}

#[test]
fn worker_threads_share_the_owners_cap_and_cancellation() {
    let held: Vec<_> = (0..MAX_REQUESTS)
        .map(|i| Request::start("cap-workers", i.to_string()).unwrap())
        .collect();
    std::thread::spawn(|| {
        assert!(Request::start("cap-workers", "overflow".into()).is_err());
        cancel("cap-workers", Some("0"));
    })
    .join()
    .unwrap();
    assert!(matches!(
        held[0].job.check(),
        Err(GitError::Unsupported(CANCELLED))
    ));
    held[1].job.check().unwrap();
}

#[test]
fn early_cancellations_expire_without_a_timer() {
    let mut early = EarlyCancellations::default();
    early.record("old".into());
    let past = Instant::now() - Duration::from_secs(1);
    early.pending.insert("old".into(), past);
    early.saturated_until = Some(past);
    early.admit("old").unwrap();
    assert!(early.pending.is_empty());
}

#[test]
fn rejected_nul_worktree_format_explains_the_git_requirement() {
    let args = ["worktree", "list", "--porcelain", "-z"];
    assert!(command_error(&args, Some(129)).to_string().contains("2.36"));
    for (command, code) in [(&args[..], 128), (&["status"][..], 129)] {
        assert!(!command_error(command, Some(code))
            .to_string()
            .contains("2.36"));
    }
}

#[cfg(all(test, windows))]
pub(super) async fn wait_until_idle() {
    let _all = tokio::time::timeout(TIME_LIMIT, SLOTS.acquire_many(WORKERS as u32))
        .await
        .unwrap()
        .unwrap();
}

#[cfg(test)]
async fn interrupt_blocked_work(expire: bool) -> GitError {
    use tokio::{sync::oneshot, time};

    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = SERIAL.lock().await;
    let request = Request::start("blocked", "read".into()).unwrap();
    let (ready, started) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let work = request.job.run(move |_| {
        ready.send(()).unwrap();
        let _ = blocked.recv();
        Ok(())
    });
    tokio::pin!(work);
    let limit = Duration::from_secs(5);
    tokio::select! {
        started = started => started.unwrap(),
        result = &mut work => panic!("worker finished before release: {result:?}"),
        _ = time::sleep(limit) => panic!("worker did not start"),
    }
    if expire {
        time::pause();
        time::advance(TIME_LIMIT + Duration::from_secs(1)).await;
        time::resume();
    } else {
        cancel("blocked", Some("read"));
    }
    let error = time::timeout(limit, work).await.unwrap().unwrap_err();
    assert_eq!(SLOTS.available_permits(), WORKERS - 1);
    release.send(()).unwrap();
    let _all = time::timeout(limit, SLOTS.acquire_many(WORKERS as u32))
        .await
        .unwrap()
        .unwrap();
    error
}

#[tokio::test]
async fn cancellation_returns_while_a_started_worker_is_blocked() {
    assert!(matches!(
        interrupt_blocked_work(false).await,
        GitError::Unsupported(CANCELLED)
    ));
}

#[tokio::test]
async fn deadline_returns_while_a_started_worker_is_blocked() {
    assert!(matches!(
        interrupt_blocked_work(true).await,
        GitError::TimedOut("worktree inspection")
    ));
}
