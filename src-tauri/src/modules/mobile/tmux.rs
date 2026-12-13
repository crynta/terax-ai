//! Places an agent that runs inside tmux. The tmux server is a daemon whose
//! parent is launchd, so walking an agent's parents never reaches a terminal.
//! Instead this finds the tmux pane the agent lives in, asks that server which
//! clients show the pane's session, and walks each client to a Terax pane or
//! an app.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::process::{self, Ancestry, Place};
use crate::modules::proc::capture::{self, Limits};

const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_OUTPUT: usize = 256 * 1024;
const FALLBACK_BINARIES: &[&str] = &[
    "/opt/homebrew/bin/tmux",
    "/usr/local/bin/tmux",
    "/opt/local/bin/tmux",
    "/usr/bin/tmux",
];
/// Phone polls come every few seconds; within this a server is not asked again.
const CACHE_TTL: Duration = Duration::from_secs(2);
const CACHE_CAP: usize = 16;
const MEMORY_CAP: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub pid: u32,
    pub session: String,
    pub activity: u64,
    /// Seconds; 0 when tmux did not say.
    pub created: u64,
}

/// What one tmux server reported: its own pid, every pane's root process with
/// the session holding it (a pane of grouped sessions is listed once per
/// session), its clients, and the second each session was last attached
/// (missing when never attached). tmux sets that second on every attach and
/// switch into the session, never on detach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub server: u32,
    pub panes: Vec<(u32, String)>,
    pub clients: Vec<Client>,
    pub last_attached: HashMap<String, u64>,
}

/// A tmux server, told apart from a later process that reuses its pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServerId {
    pub pid: u32,
    pub started: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Shown only outside private panes, as of the attach at this second.
    Public(u64),
    Private,
}

/// Where each tmux session has been seen attached, for the life of the
/// process, so a session keeps its privacy after it is detached or the
/// private tab showing it closes. Private is never downgraded.
#[derive(Debug, Default)]
pub struct Memory {
    entries: HashMap<(ServerId, String), (Seen, u64)>,
    clock: u64,
}

impl Memory {
    pub fn seen(&self, server: ServerId, session: &str) -> Option<Seen> {
        self.entries
            .get(&(server, session.to_string()))
            .map(|(seen, _)| *seen)
    }

    pub fn note(&mut self, server: ServerId, session: &str, seen: Seen) {
        self.clock += 1;
        let key = (server, session.to_string());
        let seen = match (self.entries.get(&key), seen) {
            (Some((Seen::Private, _)), _) => Seen::Private,
            (Some((Seen::Public(old), _)), Seen::Public(new)) => Seen::Public((*old).max(new)),
            (Some(_), seen) => seen,
            (None, seen) => {
                if self.entries.len() >= MEMORY_CAP {
                    self.evict();
                }
                seen
            }
        };
        self.entries.insert(key, (seen, self.clock));
    }

    /// Public marks go first, as losing one only hides a session.
    fn evict(&mut self) {
        let victim = self
            .entries
            .iter()
            .min_by_key(|(_, (seen, at))| (*seen == Seen::Private, *at))
            .map(|(key, _)| key.clone());
        if let Some(victim) = victim {
            self.entries.remove(&victim);
        }
    }

    pub fn retain_servers(&mut self, alive: impl Fn(ServerId) -> bool) {
        let mut verdicts: HashMap<ServerId, bool> = HashMap::new();
        self.entries
            .retain(|(server, _), _| *verdicts.entry(*server).or_insert_with(|| alive(*server)));
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Each server's latest answer for `CACHE_TTL`, failures included.
#[derive(Debug, Default)]
pub struct Cache {
    entries: HashMap<ServerId, (Instant, Option<Snapshot>)>,
}

impl Cache {
    pub fn get(&self, server: ServerId, now: Instant) -> Option<Option<Snapshot>> {
        self.entries
            .get(&server)
            .filter(|(at, _)| now.saturating_duration_since(*at) < CACHE_TTL)
            .map(|(_, snapshot)| snapshot.clone())
    }

    pub fn put(&mut self, server: ServerId, snapshot: Option<Snapshot>, now: Instant) {
        self.entries
            .retain(|_, (at, _)| now.saturating_duration_since(*at) < CACHE_TTL);
        if self.entries.len() >= CACHE_CAP && !self.entries.contains_key(&server) {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(server, (now, snapshot));
    }
}

/// Notes where each attached session of `snapshot` is shown. Private when
/// any client is in a private pane. Public, as of its last attach, only when
/// every client leads to a Terax pane or a named app and one of them was
/// created at or after that attach, so the attach that set it was one of
/// these clients (a private client that attached and left before this look
/// would otherwise hide behind them; a switch into the session leaves no such
/// client and marks nothing). Sessions without an agent count too, so an
/// agent started later in a session once shown privately stays private.
pub fn observe(
    snapshot: &Snapshot,
    server: ServerId,
    private: &HashSet<u32>,
    memory: &mut Memory,
    client_place: impl Fn(u32) -> Ancestry,
) {
    let places: Vec<(&Client, Ancestry)> = snapshot
        .clients
        .iter()
        .map(|client| (client, client_place(client.pid)))
        .collect();
    for (client, place) in &places {
        if matches!(place, Ancestry::Pane(pane) if private.contains(pane)) {
            memory.note(server, &client.session, Seen::Private);
        }
    }
    for (client, _) in &places {
        let session = client.session.as_str();
        let Some(&attached) = snapshot.last_attached.get(session) else {
            continue;
        };
        let showing = || {
            places
                .iter()
                .filter(move |(other, _)| other.session == session)
        };
        let known =
            showing().all(|(_, place)| matches!(place, Ancestry::Pane(_) | Ancestry::App(_)));
        let saw_attach = showing().any(|(other, _)| other.created >= attached);
        if known && saw_attach {
            memory.note(server, session, Seen::Public(attached));
        }
    }
}

/// Where the tmux pane whose root process is `root` is shown. Attached, its
/// clients decide: any in a private pane makes it private, any that leads
/// neither to a Terax pane nor to a named app (ssh, another multiplexer)
/// withholds it. Detached, it is shown only when each of its sessions is
/// either never attached or last attached no later than the attach `observe`
/// saw shown outside private panes; anything else may have been in a private
/// pane and is withheld. A session ever shown in a private pane stays private.
pub fn place_in(
    root: u32,
    snapshot: &Snapshot,
    server: ServerId,
    private: &HashSet<u32>,
    memory: &Memory,
    client_place: impl Fn(u32) -> Ancestry,
) -> Place {
    let sessions: Vec<&str> = snapshot
        .panes
        .iter()
        .filter(|(pid, _)| *pid == root)
        .map(|(_, session)| session.as_str())
        .collect();
    if sessions.is_empty() {
        return Place::Withheld;
    }
    if sessions
        .iter()
        .any(|session| memory.seen(server, session) == Some(Seen::Private))
    {
        return Place::Private;
    }
    let mut clients: Vec<(&Client, Ancestry)> = snapshot
        .clients
        .iter()
        .filter(|client| sessions.contains(&client.session.as_str()))
        .map(|client| (client, client_place(client.pid)))
        .collect();
    clients.sort_by_key(|(client, _)| std::cmp::Reverse(client.activity));
    if clients
        .iter()
        .any(|(_, place)| matches!(place, Ancestry::Pane(pane) if private.contains(pane)))
    {
        return Place::Private;
    }
    if clients
        .iter()
        .any(|(_, place)| !matches!(place, Ancestry::Pane(_) | Ancestry::App(_)))
    {
        return Place::Withheld;
    }
    if clients.is_empty() {
        let mut public = false;
        for session in &sessions {
            match (
                memory.seen(server, session),
                snapshot.last_attached.get(*session),
            ) {
                (_, None) => {}
                (Some(Seen::Public(seen)), Some(attached)) if *attached <= seen => public = true,
                _ => return Place::Withheld,
            }
        }
        return if public {
            Place::Detached
        } else {
            Place::Withheld
        };
    }
    let pane = clients.iter().find_map(|(_, place)| match place {
        Ancestry::Pane(pane) => Some(*pane),
        _ => None,
    });
    if let Some(pane) = pane {
        return Place::Pane(pane);
    }
    clients
        .into_iter()
        .find_map(|(_, place)| match place {
            Ancestry::App(app) => Some(Place::App(app)),
            _ => None,
        })
        .unwrap_or(Place::Withheld)
}

/// The sockets a server may listen on, from its command line (`-S path`,
/// `-L name`) and `TMUX_TMPDIR` in its environment, in tmux's own order.
pub fn socket_candidates(args: &[String], tmpdir: Option<&str>, uid: u32) -> Vec<PathBuf> {
    let mut socket = None;
    let mut label = None;
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        if arg == "--" || arg == "-" || !arg.starts_with('-') {
            break;
        }
        for (index, flag) in arg.char_indices().skip(1) {
            if !"cfLST".contains(flag) {
                continue;
            }
            let inline = &arg[index + flag.len_utf8()..];
            let value = if inline.is_empty() {
                rest.next().cloned()
            } else {
                Some(inline.to_string())
            };
            match flag {
                'S' => socket = value,
                'L' => label = value,
                _ => {}
            }
            break;
        }
    }
    if let Some(socket) = socket {
        let path = PathBuf::from(socket);
        return if path.is_absolute() {
            vec![path]
        } else {
            Vec::new()
        };
    }
    let label = label.unwrap_or_else(|| "default".into());
    if label.is_empty() || label.contains('/') {
        return Vec::new();
    }
    let mut dirs: Vec<&str> = Vec::new();
    if let Some(dir) = tmpdir.filter(|dir| dir.starts_with('/')) {
        dirs.push(dir);
    }
    dirs.push("/tmp");
    let mut candidates: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        let path = PathBuf::from(format!("{}/tmux-{uid}/{label}", dir.trim_end_matches('/')));
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    candidates
}

/// Arguments and environment from a `KERN_PROCARGS2` buffer: argc, the exec
/// path, NUL padding, argc arguments, then the environment up to an empty
/// string.
pub fn parse_procargs(buffer: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let argc = usize::try_from(i32::from_ne_bytes(buffer.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &buffer[4..];
    let rest = &rest[rest.iter().position(|byte| *byte == 0)?..];
    let rest = &rest[rest
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(rest.len())..];
    let mut items = rest
        .split(|byte| *byte == 0)
        .map(|item| String::from_utf8_lossy(item).into_owned());
    let args: Vec<String> = items.by_ref().take(argc).collect();
    if args.len() != argc {
        return None;
    }
    let env = items.take_while(|item| !item.is_empty()).collect();
    Some((args, env))
}

const QUERY: &[&str] = &[
    "display-message",
    "-p",
    "S #{pid}",
    ";",
    "list-panes",
    "-a",
    "-F",
    "P #{pane_pid} #{session_id} #{session_last_attached}",
    ";",
    "list-clients",
    "-F",
    "C #{client_pid} #{session_id} #{client_activity} #{client_created}",
];

/// Parses the output of `QUERY`. Any line out of shape fails the whole
/// snapshot, so a misread never places a session.
pub fn parse_snapshot(text: &str) -> Option<Snapshot> {
    let mut server = None;
    let mut panes = Vec::new();
    let mut clients = Vec::new();
    let mut last_attached: HashMap<String, u64> = HashMap::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields.as_slice() {
            ["S", pid] if server.is_none() => server = Some(pid.parse().ok()?),
            ["P", pid, session, attached] if session.starts_with('$') => {
                panes.push((pid.parse().ok()?, (*session).to_string()));
                if !attached.is_empty() {
                    let attached: u64 = attached.parse().ok()?;
                    let latest = last_attached.entry((*session).to_string()).or_default();
                    *latest = (*latest).max(attached);
                }
            }
            ["C", pid, session, activity, created] if session.starts_with('$') => {
                clients.push(Client {
                    pid: pid.parse().ok()?,
                    session: (*session).to_string(),
                    activity: activity.parse().unwrap_or(0),
                    created: created.parse().unwrap_or(0),
                })
            }
            _ => return None,
        }
    }
    Some(Snapshot {
        server: server?,
        panes,
        clients,
        last_attached,
    })
}

fn memory() -> &'static Mutex<Memory> {
    static MEMORY: OnceLock<Mutex<Memory>> = OnceLock::new();
    MEMORY.get_or_init(Mutex::default)
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Places sessions for one status reply: each tmux server is asked at most
/// once per reply, or not at all when it answered in the last `CACHE_TTL`.
pub struct Resolver<'a> {
    shells: &'a [(u32, u32)],
    private: &'a HashSet<u32>,
    snapshots: HashMap<ServerId, Option<Snapshot>>,
}

impl<'a> Resolver<'a> {
    pub fn new(shells: &'a [(u32, u32)], private: &'a HashSet<u32>) -> Self {
        let mut memory = memory().lock().expect("tmux memory poisoned");
        if !memory.is_empty() {
            memory.retain_servers(|server| process::start_time(server.pid) == Some(server.started));
        }
        Self {
            shells,
            private,
            snapshots: HashMap::new(),
        }
    }

    pub fn place(&mut self, pid: u32) -> Place {
        let shells = self.shells;
        let walk = |pid| process::ancestry(pid, shells, process::parent_pid, process::process_path);
        let (server, root) = match walk(pid) {
            Ancestry::Pane(pane) => return Place::Pane(pane),
            Ancestry::App(app) => return Place::App(app),
            Ancestry::Unknown => return Place::Unknown,
            Ancestry::Tmux { server, root } => (server, root),
        };
        let Some(started) = process::start_time(server) else {
            return Place::Withheld;
        };
        let server = ServerId {
            pid: server,
            started,
        };
        let private = self.private;
        let snapshot = self.snapshots.entry(server).or_insert_with(|| {
            let found = cached_query(server);
            if let Some(found) = &found {
                let mut memory = memory().lock().expect("tmux memory poisoned");
                observe(found, server, private, &mut memory, walk);
            }
            found
        });
        let Some(snapshot) = snapshot.as_ref() else {
            return Place::Withheld;
        };
        let memory = memory().lock().expect("tmux memory poisoned");
        place_in(root, snapshot, server, private, &memory, walk)
    }
}

fn cached_query(server: ServerId) -> Option<Snapshot> {
    if let Some(found) = cache()
        .lock()
        .expect("tmux cache poisoned")
        .get(server, Instant::now())
    {
        return found;
    }
    let found = query(server.pid);
    cache()
        .lock()
        .expect("tmux cache poisoned")
        .put(server, found.clone(), Instant::now());
    found
}

/// Asks the server over each socket it may use and accepts only an answer
/// from that same server.
fn query(server: u32) -> Option<Snapshot> {
    let (args, env) = process_args(server)?;
    let tmpdir = env
        .iter()
        .find_map(|entry| entry.strip_prefix("TMUX_TMPDIR="));
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let binary = process::process_path(server)
        .map(PathBuf::from)
        .into_iter()
        .chain(FALLBACK_BINARIES.iter().map(PathBuf::from))
        .find(|path| path.is_file())?;
    socket_candidates(&args, tmpdir, uid)
        .into_iter()
        .filter(|socket| socket.exists())
        .find_map(|socket| run_query(&binary, &socket).filter(|found| found.server == server))
}

fn run_query(binary: &Path, socket: &Path) -> Option<Snapshot> {
    let mut command = Command::new(binary);
    command
        .arg("-S")
        .arg(socket)
        .args(QUERY)
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let captured = capture::run(
        &mut command,
        QUERY_TIMEOUT,
        Limits {
            stdout: MAX_OUTPUT,
            stderr: 4096,
            stop_on_stdout_cap: true,
        },
    )
    .ok()?;
    if captured.timed_out || captured.stdout_truncated || captured.exit_code != Some(0) {
        return None;
    }
    parse_snapshot(std::str::from_utf8(&captured.stdout).ok()?)
}

#[cfg(target_os = "macos")]
fn process_args(pid: u32) -> Option<(Vec<String>, Vec<String>)> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut argmax: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: mib holds two entries and `argmax` is `size` bytes.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut argmax as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    let mut buffer = vec![0u8; usize::try_from(argmax).ok()?.min(4 * 1024 * 1024)];
    let mut size = buffer.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: mib holds three entries and the buffer is `size` bytes.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    parse_procargs(&buffer[..size.min(buffer.len())])
}

/// Only MenuTools reports pids, and it runs on macOS only.
#[cfg(not(target_os = "macos"))]
fn process_args(_pid: u32) -> Option<(Vec<String>, Vec<String>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    const OUTPUT: &str = "S 100\nP 200 $0 1000\nP 300 $1 1400\nP 300 $2 1100\n\
        C 400 $0 1796931000 1000\nC 500 $1 1796931486 1400\nC 600 $2 1796931100 1100\n";

    #[test]
    fn parses_the_server_answer() {
        let snapshot = parse_snapshot(OUTPUT).expect("snapshot");
        assert_eq!(snapshot.server, 100);
        assert_eq!(snapshot.panes.len(), 3);
        assert_eq!(
            snapshot.clients[1],
            Client {
                pid: 500,
                session: "$1".into(),
                activity: 1796931486,
                created: 1400,
            }
        );
        assert_eq!(snapshot.last_attached.get("$1"), Some(&1400));
        let never = parse_snapshot("S 100\nP 200 $0 \nC 3 $1 5 \n").expect("snapshot");
        assert_eq!(never.last_attached.get("$0"), None, "never attached");
        assert_eq!(never.clients[0].created, 0);
        assert_eq!(parse_snapshot("S 100\n").map(|s| s.panes.len()), Some(0));
        assert_eq!(parse_snapshot("P 200 $0 1\n"), None);
        assert_eq!(parse_snapshot("S 100\nP 200 $0\n"), None);
        assert_eq!(parse_snapshot("S 100\nP 200 $0 soon\n"), None);
        assert_eq!(parse_snapshot("S 100\nC 3 $0 1\n"), None);
        assert_eq!(parse_snapshot("S 100\nerror connecting\n"), None);
        assert_eq!(parse_snapshot(""), None);
    }

    const SERVER: ServerId = ServerId {
        pid: 100,
        started: 5,
    };

    fn place(client: u32) -> Ancestry {
        match client {
            400 => Ancestry::Pane(7),
            500 => Ancestry::Pane(8),
            600 => Ancestry::App("iTerm".into()),
            _ => Ancestry::Unknown,
        }
    }

    fn placed(root: u32, output: &str, private: &[u32], memory: &mut Memory) -> Place {
        let snapshot = parse_snapshot(output).unwrap();
        let private: HashSet<u32> = private.iter().copied().collect();
        observe(&snapshot, SERVER, &private, memory, place);
        place_in(root, &snapshot, SERVER, &private, memory, place)
    }

    #[test]
    fn places_a_pane_by_the_clients_of_its_sessions() {
        let mut memory = Memory::default();
        assert_eq!(placed(200, OUTPUT, &[], &mut memory), Place::Pane(7));
        assert_eq!(
            placed(300, OUTPUT, &[], &mut memory),
            Place::Pane(8),
            "a pane in grouped sessions is shown by the clients of each, a Terax pane first"
        );
        assert_eq!(
            placed(300, "S 100\nP 300 $2 1\nC 600 $2 1 1\n", &[], &mut memory),
            Place::App("iTerm".into())
        );
        assert_eq!(placed(999, OUTPUT, &[], &mut memory), Place::Withheld);
        assert_eq!(
            placed(
                300,
                "S 100\nP 300 $1 3\nC 500 $1 2 2\nC 700 $1 3 3\n",
                &[],
                &mut memory
            ),
            Place::Withheld,
            "a client over ssh or in another multiplexer withholds the session"
        );
        assert_eq!(
            placed(200, OUTPUT, &[7], &mut memory),
            Place::Private,
            "any client in a private pane makes it private"
        );
    }

    #[test]
    fn most_recently_active_client_comes_first() {
        let snapshot =
            parse_snapshot("S 1\nP 2 $0 1\nC 3 $0 10 1\nC 4 $0 30 1\nC 5 $0 20 1\nC 6 $0 5 1\n")
                .unwrap();
        let place = |client: u32| Ancestry::Pane(client * 10);
        assert_eq!(
            place_in(
                2,
                &snapshot,
                SERVER,
                &HashSet::new(),
                &Memory::default(),
                place
            ),
            Place::Pane(40)
        );
    }

    #[test]
    fn a_session_once_shown_in_a_private_pane_stays_private() {
        let mut memory = Memory::default();
        let attached = "S 100\nP 200 $0 10\nC 400 $0 1 10\n";
        let detached = "S 100\nP 200 $0 10\n";
        assert_eq!(placed(200, attached, &[7], &mut memory), Place::Private);
        assert_eq!(
            placed(200, detached, &[], &mut memory),
            Place::Private,
            "detached, or its private tab closed"
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 20\nC 500 $0 1 20\n", &[], &mut memory),
            Place::Private,
            "attached later from a pane that is not private"
        );
        let other = ServerId {
            pid: 100,
            started: 6,
        };
        let snapshot = parse_snapshot(detached).unwrap();
        assert_eq!(
            place_in(200, &snapshot, other, &HashSet::new(), &memory, place),
            Place::Withheld,
            "a later server with the same pid starts with no memory"
        );
        placed(
            900,
            "S 100\nP 900 $5 10\nP 901 $6 10\nC 400 $6 1 10\n",
            &[7],
            &mut memory,
        );
        assert_eq!(memory.seen(SERVER, "$5"), None, "only the session shown");
        placed(
            900,
            "S 100\nP 900 $5 30\nC 400 $5 1 30\n",
            &[7],
            &mut memory,
        );
        assert_eq!(
            placed(901, "S 100\nP 901 $5 40\nC 500 $5 1 40\n", &[], &mut memory),
            Place::Private,
            "an agent started later in a session once shown privately"
        );
    }

    #[test]
    fn a_detached_session_is_shown_only_when_no_attach_followed_a_public_one() {
        let mut memory = Memory::default();
        assert_eq!(
            placed(200, "S 100\nP 200 $0 1000\n", &[], &mut memory),
            Place::Withheld,
            "attached before we ever looked: possibly from a private tab"
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 \n", &[], &mut memory),
            Place::Withheld,
            "never attached and never seen"
        );
        assert_eq!(
            placed(
                200,
                "S 100\nP 200 $0 1000\nC 600 $0 1 1000\n",
                &[],
                &mut memory
            ),
            Place::App("iTerm".into())
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 1000\n", &[], &mut memory),
            Place::Detached,
            "the last attach is the one seen, in the same second"
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 1001\n", &[], &mut memory),
            Place::Withheld,
            "attached since we looked, from wherever, then detached"
        );
        assert_eq!(
            placed(
                200,
                "S 100\nP 200 $0 1200\nC 600 $0 1 1200\n",
                &[],
                &mut memory
            ),
            Place::App("iTerm".into())
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 1200\n", &[], &mut memory),
            Place::Detached,
            "a later public attach moves the mark"
        );

        let mut memory = Memory::default();
        assert_eq!(
            placed(
                200,
                "S 100\nP 200 $0 1000\nC 600 $0 1 900\n",
                &[],
                &mut memory
            ),
            Place::App("iTerm".into())
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 1000\n", &[], &mut memory),
            Place::Withheld,
            "the last attach was by no client we saw: one that attached and left first"
        );

        let mut memory = Memory::default();
        let grouped = "S 100\nP 300 $1 50\nP 300 $2 60\nC 500 $1 1 50\n";
        assert_eq!(placed(300, grouped, &[], &mut memory), Place::Pane(8));
        assert_eq!(
            placed(300, "S 100\nP 300 $1 50\nP 300 $2 60\n", &[], &mut memory),
            Place::Withheld,
            "a grouped session attached where we did not see"
        );
        assert_eq!(
            placed(300, "S 100\nP 300 $1 50\nP 300 $2 \n", &[], &mut memory),
            Place::Detached,
            "a grouped session never attached shows nothing"
        );

        let mut memory = Memory::default();
        assert_eq!(
            placed(200, "S 100\nP 200 $0 70\nC 700 $0 1 70\n", &[], &mut memory),
            Place::Withheld
        );
        assert_eq!(
            placed(200, "S 100\nP 200 $0 70\n", &[], &mut memory),
            Place::Withheld,
            "an unknown client marks nothing"
        );
    }

    #[test]
    fn memory_is_bounded_and_forgets_ended_servers() {
        let mut memory = Memory::default();
        let gone = ServerId { pid: 9, started: 1 };
        memory.note(gone, "$0", Seen::Private);
        memory.note(SERVER, "$secret", Seen::Private);
        for index in 0..MEMORY_CAP {
            memory.note(SERVER, &format!("${index}"), Seen::Public(1));
        }
        assert_eq!(memory.entries.len(), MEMORY_CAP);
        assert_eq!(
            memory.seen(SERVER, "$secret"),
            Some(Seen::Private),
            "public marks are evicted before private ones"
        );
        assert_eq!(memory.seen(gone, "$0"), Some(Seen::Private));
        assert_eq!(
            memory.seen(SERVER, "$0"),
            None,
            "the oldest public mark went"
        );
        memory.note(SERVER, "$secret", Seen::Public(9));
        assert_eq!(memory.seen(SERVER, "$secret"), Some(Seen::Private));
        memory.note(SERVER, "$5", Seen::Public(9));
        memory.note(SERVER, "$5", Seen::Public(4));
        assert_eq!(memory.seen(SERVER, "$5"), Some(Seen::Public(9)));
        memory.retain_servers(|server| server == SERVER);
        assert_eq!(memory.seen(gone, "$0"), None);
        assert_eq!(memory.entries.len(), MEMORY_CAP - 1);
    }

    #[test]
    fn answers_are_reused_briefly() {
        let mut cache = Cache::default();
        let start = Instant::now();
        let snapshot = parse_snapshot(OUTPUT);
        cache.put(SERVER, snapshot.clone(), start);
        assert_eq!(
            cache.get(SERVER, start + Duration::from_secs(1)),
            Some(snapshot)
        );
        assert_eq!(cache.get(SERVER, start + CACHE_TTL), None);
        let other = ServerId {
            pid: 100,
            started: 6,
        };
        assert_eq!(
            cache.get(other, start),
            None,
            "keyed by the server's start too"
        );
        cache.put(other, None, start);
        assert_eq!(
            cache.get(other, start),
            Some(None),
            "a failure is reused as briefly"
        );
        for pid in 0..(CACHE_CAP as u32 + 4) {
            cache.put(
                ServerId { pid, started: 0 },
                None,
                start + Duration::from_millis(u64::from(pid)),
            );
        }
        assert_eq!(cache.entries.len(), CACHE_CAP);
        cache.put(SERVER, None, start + CACHE_TTL * 2);
        assert_eq!(cache.entries.len(), 1, "expired answers are dropped");
    }

    #[test]
    fn finds_the_socket_from_the_server_command_line() {
        let uid = 501;
        assert_eq!(
            socket_candidates(&strings(&["tmux", "new", "-s", "work"]), None, uid),
            vec![PathBuf::from("/tmp/tmux-501/default")]
        );
        assert_eq!(
            socket_candidates(&strings(&["tmux", "-2u", "-L", "work", "new"]), None, uid),
            vec![PathBuf::from("/tmp/tmux-501/work")]
        );
        assert_eq!(
            socket_candidates(&strings(&["tmux", "-Lwork"]), Some("/var/run/"), uid),
            vec![
                PathBuf::from("/var/run/tmux-501/work"),
                PathBuf::from("/tmp/tmux-501/work")
            ]
        );
        assert_eq!(
            socket_candidates(
                &strings(&["tmux", "-f", "/x.conf", "-S", "/s/sock", "-L", "x", "attach"]),
                None,
                uid
            ),
            vec![PathBuf::from("/s/sock")]
        );
        assert_eq!(
            socket_candidates(&strings(&["tmux", "new", "-S", "/s/sock"]), None, uid),
            vec![PathBuf::from("/tmp/tmux-501/default")],
            "options after the command belong to the command"
        );
        assert!(socket_candidates(&strings(&["tmux", "-S", "rel/sock"]), None, uid).is_empty());
        assert!(socket_candidates(&strings(&["tmux", "-L", "a/b"]), None, uid).is_empty());
        assert_eq!(
            socket_candidates(&strings(&["tmux"]), Some("relative"), uid),
            vec![PathBuf::from("/tmp/tmux-501/default")]
        );
    }

    #[test]
    fn parses_process_arguments_and_environment() {
        let mut buffer = 3i32.to_ne_bytes().to_vec();
        buffer.extend_from_slice(b"/opt/homebrew/bin/tmux\0\0\0\0");
        buffer.extend_from_slice(b"tmux\0-L\0work\0TMUX_TMPDIR=/x\0HOME=/h\0\0\0junk\0");
        assert_eq!(
            parse_procargs(&buffer),
            Some((
                strings(&["tmux", "-L", "work"]),
                strings(&["TMUX_TMPDIR=/x", "HOME=/h"])
            ))
        );
        let mut short = 3i32.to_ne_bytes().to_vec();
        short.extend_from_slice(b"/bin/tmux\0tmux\0");
        assert_eq!(parse_procargs(&short), None);
        assert_eq!(parse_procargs(b"\x01"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_own_arguments() {
        let (args, env) = process_args(std::process::id()).expect("own arguments");
        assert_eq!(args.len(), std::env::args().count());
        assert!(env.iter().any(|entry| entry.starts_with("PATH=")));
    }
}
