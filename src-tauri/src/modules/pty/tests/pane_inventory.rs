use super::*;
use crate::modules::pty::PtyState;
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::Weak;

const MAX_CHILDREN: usize = 32;
const MAX_THREADS: usize = 64;
const MAX_BYTES: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Cancelled,
    Stale,
    Unavailable,
    Limit,
}

type Observation<T> = Result<T, Failure>;

impl From<std::io::Error> for Failure {
    fn from(_: std::io::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Stat {
    parent: u32,
    group: u32,
    session: u32,
    tty: i32,
    tty_foreground: i32,
    start_ticks: u64,
    comm: Option<String>,
}

fn stat(pid: u32, text: &str) -> Option<Stat> {
    let (number, rest) = text.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(") ")?;
    let mut fields = rest.split_ascii_whitespace();
    if number.parse::<u32>().ok()? != pid
        || !matches!(fields.next()?, "R" | "S" | "D" | "T" | "t" | "I")
    {
        return None;
    }
    Some(Stat {
        parent: fields.next()?.parse().ok()?,
        group: fields.next()?.parse().ok()?,
        session: fields.next()?.parse().ok()?,
        tty: fields.next()?.parse().ok()?,
        tty_foreground: fields.next()?.parse().ok()?,
        // After tpgid (field 8), starttime is field 22.
        start_ticks: fields.nth(13)?.parse().ok()?,
        comm: (!name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control))
            .then(|| name.to_owned()),
    })
}

// A held proc directory stays tied to the original task even if another
// process gets the same PID and start tick. Never reopen it by number.
struct Pin {
    pid: u32,
    directory: File,
}

impl Pin {
    fn open(pid: u32) -> Observation<Self> {
        if pid == 0 {
            return Err(Failure::Unavailable);
        }
        Ok(Self {
            pid,
            directory: File::open(format!("/proc/{pid}"))?,
        })
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))
    }

    fn stat(&self) -> Observation<Stat> {
        stat(self.pid, &bounded(self.path().join("stat"))?).ok_or(Failure::Unavailable)
    }

    fn verify(&self, expected: &Stat) -> Observation<()> {
        if self.stat()? != *expected {
            return Err(Failure::Stale);
        }
        Ok(())
    }
}

fn bounded(path: PathBuf) -> Observation<String> {
    let mut text = String::new();
    let bytes = File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_string(&mut text)?;
    if bytes > MAX_BYTES {
        return Err(Failure::Limit);
    }
    Ok(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    owner: Arc<str>,
    pane: u32,
    pty: u32,
}

type Focus = watch::Sender<Option<Target>>;

struct Request<'a> {
    state: &'a PtyState,
    session: Weak<Session>,
    focus: watch::Receiver<Option<Target>>,
    cancel: watch::Receiver<bool>,
    started: Instant,
}

struct Pending<'a> {
    request: Request<'a>,
    target: Target,
    foreground: Option<u32>,
    // Shell first, then descendants in traversal order.
    tree: Vec<(Pin, Stat)>,
}

#[derive(Debug)]
struct Snapshot {
    target: Target,
    verified_at: Instant,
    // Concurrent forks can be missed. An empty sample is not proof of idle.
    tasks: Vec<Task>,
}

#[derive(Debug)]
struct Task {
    comm: Option<String>,
    in_foreground: Option<bool>,
}

// The waiter may already be running. Bind the opened proc directory to
// this master before reading the tree, and repeat at consumption.
fn foreground(session: &Session, root: &Pin) -> Observation<Option<u32>> {
    let master = session
        .master
        .try_lock()
        .map_err(|_| Failure::Unavailable)?;
    let master = master.as_ref().ok_or(Failure::Stale)?;
    let fd = master.as_raw_fd().ok_or(Failure::Unavailable)?;
    // SAFETY: the locked master owns fd throughout this read-only query.
    let sid = unsafe { libc::tcgetsid(fd) };
    if sid <= 0 {
        return Err(Failure::Unavailable);
    }
    if sid as u32 != root.pid || root.pid != session.shell_pid {
        return Err(Failure::Stale);
    }
    Ok(master
        .process_group_leader()
        .filter(|&group| group > 0)
        .map(|group| group as u32))
}

fn in_foreground(shell: &Stat, task: &Stat, leader: Option<u32>) -> Option<bool> {
    if shell.tty == 0 || task.tty != shell.tty || task.session != shell.session || task.group == 0 {
        return None;
    }
    let leader = leader?;
    if shell.tty_foreground != leader as i32 || task.tty_foreground != shell.tty_foreground {
        return None;
    }
    // Without job control even an asynchronous child can share the shell group.
    if task.group == shell.group && leader == shell.group {
        return None;
    }
    Some(task.group == leader)
}

impl<'a> Request<'a> {
    fn check(&self) -> Observation<()> {
        if *self.cancel.borrow() || self.cancel.has_changed().unwrap_or(true) {
            return Err(Failure::Cancelled);
        }
        // A -> B -> A still invalidates work dispatched for the first A.
        if self.focus.has_changed().map_err(|_| Failure::Cancelled)? {
            return Err(Failure::Stale);
        }
        if self.started.elapsed() >= Duration::from_secs(1) {
            return Err(Failure::Limit);
        }
        Ok(())
    }

    fn current(&self, target: &Target) -> Observation<Arc<Session>> {
        self.check()?;
        let session = self.session.upgrade().ok_or(Failure::Stale)?;
        {
            let sessions = self
                .state
                .sessions
                .try_read()
                .map_err(|_| Failure::Unavailable)?;
            let (id, latest) = PtyState::latest_pane(&sessions, target.pane, Some(&target.owner))
                .ok_or(Failure::Stale)?;
            if id != target.pty || !Arc::ptr_eq(latest, &session) {
                return Err(Failure::Stale);
            }
        }
        if session.queue_closed() || session.output.exit_deadline().is_some() {
            return Err(Failure::Stale);
        }
        Ok(session)
    }

    fn collect(self) -> Observation<Pending<'a>> {
        let target = self.focus.borrow().clone().ok_or(Failure::Stale)?;
        let session = self.current(&target)?;
        let root = Pin::open(session.shell_pid)?;
        let foreground = foreground(&session, &root)?;
        drop(session);
        let shell = root.stat()?;
        if shell.parent != std::process::id() || shell.session != root.pid {
            return Err(Failure::Stale);
        }
        let mut tree = vec![(root, shell)];
        let mut threads = 0;
        let mut index = 0;
        // Walk only child lists reachable from this shell. A missing list
        // (including CONFIG_PROC_CHILDREN disabled) cannot establish idle.
        while index < tree.len() {
            self.check()?;
            let parent = &tree[index].0;
            let parent_pid = parent.pid;
            let entries = fs::read_dir(parent.path().join("task"))?;
            let before = threads;
            for entry in entries {
                self.check()?;
                threads += 1;
                if threads > MAX_THREADS {
                    return Err(Failure::Limit);
                }
                let list = bounded(entry?.path().join("children"))?;
                for word in list.split_ascii_whitespace() {
                    self.check()?;
                    if tree.len() > MAX_CHILDREN {
                        return Err(Failure::Limit);
                    }
                    let pid = word.parse().map_err(|_| Failure::Unavailable)?;
                    if tree.iter().any(|(pin, _)| pin.pid == pid) {
                        return Err(Failure::Stale);
                    }
                    let child = Pin::open(pid)?;
                    let info = child.stat()?;
                    if info.parent != parent_pid {
                        return Err(Failure::Stale);
                    }
                    tree.push((child, info));
                }
            }
            if threads == before {
                return Err(Failure::Unavailable);
            }
            index += 1;
        }
        Ok(Pending {
            request: self,
            target,
            foreground,
            tree,
        })
    }
}

impl Pending<'_> {
    fn consume(self) -> Observation<Snapshot> {
        let request = self.request;
        request.current(&self.target)?;
        // Validate leaves before their ancestors. No name crosses the
        // consumption boundary unless the entire pinned chain survived.
        for (pin, expected) in self.tree.iter().rev() {
            request.check()?;
            pin.verify(expected)?;
        }
        let (root, shell) = &self.tree[0];
        let tasks = self.tree[1..]
            .iter()
            .map(|(_, task)| Task {
                comm: task.comm.clone(),
                in_foreground: in_foreground(shell, task, self.foreground),
            })
            .collect();
        if foreground(request.current(&self.target)?.as_ref(), root)? != self.foreground {
            return Err(Failure::Stale);
        }
        request.check()?;
        Ok(Snapshot {
            target: self.target,
            verified_at: Instant::now(),
            tasks,
        })
    }
}

fn wait_until(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "PTY fixture timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

// Session::drop normally invokes its killer, including after child.wait().
// This fixture finishes via PTY input and never signals a numeric PID.
#[derive(Debug)]
struct NoSignals;

impl ChildKiller for NoSignals {
    fn kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Self)
    }
}

// Both jobs block on bounded reads, one on the coprocess pipe and one
// on the foreground tty. The shell waits for both before exiting.
const JOBS: &str = r#"
set -m || exit 1
coproc WORKER { printf 'ok\n'; read -r -t 90 reply; }
worker=$WORKER_PID
read -r -t 5 -u "${WORKER[0]}" ready || exit 2
(printf 'inventory-ready'; read -r -t 90 line)
result=$?
printf 'done\n' >&"${WORKER[1]}" || exit 3
wait "$worker" || exit 4
exit "$result"
"#;

struct Pane<'a> {
    state: &'a PtyState,
    target: Target,
    session: Arc<Session>,
    reaped: Option<std_mpsc::Receiver<()>>,
}

impl<'a> Pane<'a> {
    fn open(state: &'a Arc<PtyState>, focus: &Focus, owner: &str, pane: u32) -> Self {
        let id = state.next_id.fetch_add(1, Ordering::Relaxed);
        let target = Target {
            owner: Arc::from(owner),
            pane,
            pty: id,
        };
        let (mut host, reaped) = host(id, &state.hub);
        host.owner = target.owner.clone();
        host.pane_id = Some(pane);
        host.class = PresentationClass::Hidden;
        state
            .begin_open(id, host.owner.clone(), Some(pane), || true)
            .unwrap();
        let registry = state.clone();
        let focus = focus.clone();
        host.commit_open = Some(Box::new(move |session| {
            *session.killer.lock().unwrap() = Box::new(NoSignals);
            registry.finish_open(id, session, || {
                // Invalidate at publication under the registry write lock.
                // Removing the replacement must never revive the old read.
                focus.send_if_modified(|active| {
                    let replaces = active.as_ref().is_some_and(|old| {
                        old.owner == session.owner && old.pane == pane && old.pty < id
                    });
                    if replaces {
                        *active = None;
                    }
                    replaces
                });
            })
        }));
        let session = spawn_with(host, PtySize::default(), || {
            let mut cmd = CommandBuilder::new("/bin/bash");
            cmd.env_clear();
            cmd.cwd("/");
            cmd.args(["--noprofile", "--norc", "-c", JOBS]);
            Ok(cmd)
        })
        .unwrap();
        let guard = Self {
            state,
            target,
            session,
            reaped: Some(reaped),
        };
        wait_until(|| guard.session.output.summary().pending_len >= 15);
        guard
    }

    fn select(&self, focus: &Focus, seq: u64) {
        let report = |target: &Target, class| {
            self.state.hub.submit(Command::SetPresentation {
                label: target.owner.clone(),
                ids: vec![target.pty],
                class,
                seq,
            });
        };
        if let Some(old) = focus
            .send_replace(Some(self.target.clone()))
            .filter(|old| old != &self.target)
        {
            report(&old, PresentationClass::Hidden);
        }
        report(&self.target, PresentationClass::Focused);
    }

    fn request(&self, focus: &Focus, stop: &watch::Sender<bool>) -> Request<'a> {
        Request {
            state: self.state,
            session: Arc::downgrade(&self.session),
            focus: focus.subscribe(),
            cancel: stop.subscribe(),
            started: Instant::now(),
        }
    }
}

impl Drop for Pane<'_> {
    fn drop(&mut self) {
        drop(self.state.take(self.target.pty));
        if self.session.output.exit_deadline().is_none() {
            queue_reply(&self.session.input, vec![b'\r']);
        }
        self.session.close_output();
        let Some(reaped) = self.reaped.take() else {
            return;
        };
        let result = reaped.recv_timeout(Duration::from_secs(5));
        if !thread::panicking() {
            result.unwrap();
            assert_eq!(self.session.output.summary().exit_code, Some(0));
        }
    }
}

fn assert_gone(pending: &Pending<'_>) {
    assert_eq!(pending.tree.len(), 3);
    for (pin, _) in &pending.tree {
        let error = File::open(pin.path().join("stat")).unwrap_err();
        assert!(
            matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)),
            "{error}"
        );
    }
}

#[test]
fn ten_real_ptys_switch_foreground_and_background_jobs_and_release() {
    let state = Arc::new(PtyState::default());
    let focus = watch::channel(None).0;
    let stop = watch::channel(false).0;
    let start = Instant::now();
    let panes: Vec<_> = (1..=10)
        .map(|id| Pane::open(&state, &focus, "main", id))
        .collect();
    // Let the real hub report visibility via its queue state. No renderer
    // or terminal model is needed for this scheduling check.
    #[cfg(feature = "native-vt")]
    for pane in &panes {
        pane.session.output.enable_native();
    }
    let opened = Instant::now();
    for pane in &panes {
        pane.select(&focus, u64::from(pane.target.pty));
        #[cfg(feature = "native-vt")]
        wait_until(|| {
            panes.iter().all(|other| {
                other.session.output.summary().native_needs_frame == (other.target == pane.target)
            })
        });
        let snapshot = pane
            .request(&focus, &stop)
            .collect()
            .unwrap()
            .consume()
            .unwrap();
        assert_eq!(snapshot.target, pane.target);
        assert!(snapshot.verified_at >= opened);
        assert_eq!(snapshot.tasks.len(), 2);
        for role in [true, false] {
            assert!(snapshot
                .tasks
                .iter()
                .any(|task| task.comm.is_some() && task.in_foreground == Some(role)));
        }
        assert_eq!(stop.receiver_count(), 0);
        assert_eq!(focus.receiver_count(), 0);
    }
    // A reply from the same hub orders the presentation commands above.
    let _frontend = Frontend::open(&state.hub, "main");
    let switched = Instant::now();
    let last = panes.last().unwrap();
    let pending = last.request(&focus, &stop).collect().unwrap();
    queue_reply(&last.session.input, vec![b'\r']);
    wait_until(|| last.session.output.exit_deadline().is_some());
    assert_eq!(state.pane_pty("main", 10), Some(10));
    assert_gone(&pending);
    assert_eq!(pending.consume().unwrap_err(), Failure::Stale);
    let weak: Vec<_> = panes
        .iter()
        .map(|pane| Arc::downgrade(&pane.session))
        .collect();
    drop(panes);
    wait_until(|| weak.iter().all(|session| session.upgrade().is_none()));
    assert!(state.sessions.read().unwrap().is_empty());
    assert_eq!(stop.receiver_count(), 0);
    eprintln!(
        "ten PTYs open {:?}, select and inspect {:?}, exit and release {:?}",
        opened - start,
        switched - opened,
        switched.elapsed()
    );
}

#[test]
fn removing_a_replacement_cannot_revive_a_request_for_the_same_pane() {
    let state = Arc::new(PtyState::default());
    let focus = watch::channel(None).0;
    let stop = watch::channel(false).0;
    let first = Pane::open(&state, &focus, "main", 7);
    let other = Pane::open(&state, &focus, "other", 7);
    first.select(&focus, 1);
    let pending = first.request(&focus, &stop).collect().unwrap();
    assert_eq!(
        foreground(&other.session, &pending.tree[0].0),
        Err(Failure::Stale)
    );
    assert_eq!(pending.consume().unwrap().target, first.target);
    let pending = first.request(&focus, &stop).collect().unwrap();
    other.select(&focus, 2);
    assert!(matches!(
        first.request(&focus, &stop).collect(),
        Err(Failure::Stale)
    ));
    first.select(&focus, 3);
    assert_eq!(pending.consume().unwrap_err(), Failure::Stale);

    // No focus report occurs during this 1 -> 3 -> 1 transition.
    let pending = first.request(&focus, &stop).collect().unwrap();
    let next = Pane::open(&state, &focus, "main", 7);
    assert_eq!(state.pane_pty("main", 7), Some(3));
    drop(next);
    assert_eq!(state.pane_pty("main", 7), Some(1));
    assert_eq!(pending.consume().unwrap_err(), Failure::Stale);
    assert!(matches!(
        first.request(&focus, &stop).collect(),
        Err(Failure::Stale)
    ));
    first.select(&focus, 4);
    let mut expired = first.request(&focus, &stop);
    expired.started -= Duration::from_secs(2);
    assert!(matches!(expired.collect(), Err(Failure::Limit)));
    let pending = first.request(&focus, &stop).collect().unwrap();
    stop.send(true).unwrap();
    assert_eq!(pending.consume().unwrap_err(), Failure::Cancelled);
    assert!(matches!(
        first.request(&focus, &stop).collect(),
        Err(Failure::Cancelled)
    ));
    let stop = watch::channel(false).0;
    let pending = first.request(&focus, &stop).collect().unwrap();
    drop(focus);
    assert_eq!(pending.consume().unwrap_err(), Failure::Cancelled);
    assert_eq!(stop.receiver_count(), 0);
}

#[test]
fn unwinding_reaps_the_shell_and_both_jobs_without_signals() {
    let state = Arc::new(PtyState::default());
    let focus = watch::channel(None).0;
    let stop = watch::channel(false).0;
    let mut pane = Pane::open(&state, &focus, "main", 7);
    pane.select(&focus, 1);
    let pending = pane.request(&focus, &stop).collect().unwrap();
    let session = Arc::clone(&pane.session);
    let reaped = pane.reaped.take().unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _guard = pane;
        panic!("fixture interrupted");
    }));
    assert!(outcome.is_err());
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(session.output.summary().exit_code, Some(0));
    drop(session);
    wait_until(|| pending.request.session.upgrade().is_none());
    assert_gone(&pending);
    assert_eq!(pending.consume().unwrap_err(), Failure::Stale);
}

fn record(parent: u32, group: u32, ticks: u64) -> String {
    format!("42 (a b) c) S {parent} {group} 9 123 12 0 0 0 0 0 0 0 0 0 0 0 0 0 {ticks} 99")
}

#[test]
fn job_control_requires_the_same_terminal_and_confirmed_group() {
    let mut shell = stat(42, &record(1, 9, 100)).unwrap();
    let mut child = stat(42, &record(9, 12, 150)).unwrap();
    assert_eq!(child.comm.as_deref(), Some("a b) c"));
    assert_eq!(child.start_ticks, 150);
    assert_eq!(in_foreground(&shell, &child, Some(12)), Some(true));
    assert_eq!(in_foreground(&shell, &child, Some(9)), None);
    shell.tty_foreground = 9;
    child.tty_foreground = 9;
    assert_eq!(in_foreground(&shell, &child, Some(9)), Some(false));
    assert_eq!(in_foreground(&shell, &child, None), None);
    assert_eq!(in_foreground(&shell, &shell, Some(9)), None);
    child.tty = 0;
    assert_eq!(in_foreground(&shell, &child, Some(9)), None);
    assert!(stat(42, &record(1, 9, 100).replace(" S ", " Z ")).is_none());
    assert!(stat(42, "42 (truncated) S 1 2").is_none());
}

#[test]
fn simulated_same_tick_pid_reuse_cannot_replace_a_pinned_directory() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("42");
    fs::create_dir(&path).unwrap();
    let original = record(7, 42, 100);
    fs::write(path.join("stat"), &original).unwrap();
    let pin = Pin {
        pid: 42,
        directory: File::open(&path).unwrap(),
    };
    let expected = pin.stat().unwrap();
    fs::write(path.join("stat"), record(8, 42, 100)).unwrap();
    assert_eq!(pin.verify(&expected), Err(Failure::Stale));
    fs::write(path.join("stat"), record(7, 42, 101)).unwrap();
    assert_eq!(pin.verify(&expected), Err(Failure::Stale));
    fs::remove_file(path.join("stat")).unwrap();
    fs::rename(&path, fixture.path().join("retired")).unwrap();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("stat"), original).unwrap();
    assert_eq!(pin.verify(&expected), Err(Failure::Unavailable));
    assert_eq!(bounded(path.join("children")), Err(Failure::Unavailable));
    fs::write(path.join("children"), vec![b' '; MAX_BYTES + 1]).unwrap();
    assert_eq!(bounded(path.join("children")), Err(Failure::Limit));
}
