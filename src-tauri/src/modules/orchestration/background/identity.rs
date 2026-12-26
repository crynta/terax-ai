use super::*;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use terax_control_protocol::channel::{unix::process, PeerIdentity};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub pid: u32,
    pub start: u64,
    pub session: String,
    pub job: String,
    pub cwd: String,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registry {
    pid: u32,
    proc_start: String,
    session_id: String,
    job_id: String,
    kind: String,
    cwd: String,
    name: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    session_id: String,
    state: String,
    name: Option<String>,
}
fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 64 * 1024 {
        return None;
    }
    serde_json::from_reader(file.take(64 * 1024)).ok()
}
pub(super) fn executable(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let len =
            unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
        if len <= 0 {
            return None;
        }
        path.truncate(path.iter().position(|b| *b == 0)?);
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_vec(path)))
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
}
/// The words of a process's command line as they are now, never kept: Claude
/// renames its client when that leaves the session it was opened for.
fn words(pid: u32) -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    let line = {
        let mut max: libc::c_int = 0;
        let mut size = std::mem::size_of_val(&max);
        let mut name = [libc::CTL_KERN, libc::KERN_ARGMAX];
        // SAFETY: both calls get the exact capacity of the buffer they fill.
        if unsafe {
            libc::sysctl(
                name.as_mut_ptr(),
                2,
                (&mut max as *mut libc::c_int).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } != 0
        {
            return None;
        }
        let mut size = usize::try_from(max).ok()?;
        let mut data = vec![0u8; size];
        let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        if unsafe {
            libc::sysctl(
                name.as_mut_ptr(),
                3,
                data.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } != 0
        {
            return None;
        }
        data.truncate(size);
        arguments(&data)?
    };
    #[cfg(target_os = "linux")]
    let line = {
        let mut data = Vec::new();
        std::fs::File::open(format!("/proc/{pid}/cmdline"))
            .ok()?
            .take(4096)
            .read_to_end(&mut data)
            .ok()?;
        data
    };
    let line = String::from_utf8_lossy(&line);
    let mut words: Vec<_> = line.split('\0').filter(|w| !w.is_empty()).collect();
    if let [title] = words[..] {
        words = title.split_whitespace().collect();
    }
    Some(words.into_iter().map(str::to_owned).collect())
}

/// `KERN_PROCARGS2`: the count, the program's path and padding, then the
/// arguments. The environment follows and is not looked at.
#[cfg(target_os = "macos")]
fn arguments(data: &[u8]) -> Option<Vec<u8>> {
    let (count, rest) = data.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let rest = &rest[rest.iter().position(|b| *b == 0)?..];
    let rest = &rest[rest.iter().position(|b| *b != 0)?..];
    let end = rest
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == 0)
        .nth(count.checked_sub(1)?)
        .map(|(at, _)| at)?;
    Some(rest[..end].to_vec())
}

/// The only pane whose foreground program is Claude's client for this job.
/// Two of them, or a client that has moved on, leave it open.
pub(super) fn showing(
    id: &Identity,
    binary: &Path,
    panes: Vec<(u32, u32, u32)>,
) -> Option<(u32, u32)> {
    let mut found = panes.into_iter().filter(|(_, _, pid)| {
        executable(*pid)
            .and_then(|p| p.canonicalize().ok())
            .as_deref()
            == Some(binary)
            && words(*pid).is_some_and(|w| {
                matches!(&w[..], [_, attach, job]
                    if attach == "attach" && (*job == id.job || *job == id.session))
            })
    });
    let (pane, pty, _) = found.next()?;
    found.next().is_none().then_some((pane, pty))
}

fn registry_start(start: &str, native: u64) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(date) = i64::try_from(native)
            .ok()
            .and_then(chrono::DateTime::from_timestamp_micros)
        else {
            return false;
        };
        let expected = date.format("%a %b %e %T %Y").to_string();
        !start.is_empty() && expected.split_whitespace().eq(start.split_whitespace())
    }
    #[cfg(target_os = "linux")]
    {
        native.to_string() == start
    }
}

impl Identity {
    pub fn live(&self) -> bool {
        process(self.pid).is_ok_and(|p| p.start == self.start)
    }
}

// Only ancestors of the authenticated peer are candidates, never a PID from JSON.
pub(super) fn resolve(
    peer: PeerIdentity,
    home: &Path,
    binary: &Path,
) -> Result<Option<(Identity, String)>> {
    resolve_process(peer.pid(), peer.start(), home, binary)
}
fn resolve_process(
    peer: u32,
    start: u64,
    home: &Path,
    binary: &Path,
) -> Result<Option<(Identity, String)>> {
    let first = process(peer).map_err(|_| door::unknown())?;
    if first.start != start {
        return Err(door::unknown());
    }
    let mut chain = vec![(peer, first)];
    let mut pid = first.parent;
    for _ in 0..64 {
        if pid <= 1 {
            return Ok(None);
        }
        let state = process(pid).map_err(|_| door::unknown())?;
        chain.push((pid, state));
        let record = read::<Registry>(&home.join("sessions").join(format!("{pid}.json")));
        let claude = executable(pid)
            .and_then(|p| p.canonicalize().ok())
            .as_deref()
            == Some(binary);
        if let Some(record) = record.filter(|r| r.kind == "bg") {
            let job_path = home.join("jobs").join(&record.job_id);
            let valid = record.pid == pid
                && valid_thread_id(&record.session_id)
                && record.job_id.len() == 8
                && record.session_id.starts_with(&record.job_id)
                && job_path.symlink_metadata().is_ok_and(|m| m.is_dir())
                && registry_start(&record.proc_start, state.start)
                && claude;
            if !valid {
                return Err(door::unknown());
            }
            let job: Job = read(&job_path.join("state.json")).ok_or_else(door::unknown)?;
            if job.session_id != record.session_id
                || matches!(
                    job.state.as_str(),
                    "stopped" | "completed" | "failed" | "archived"
                )
            {
                return Err(door::unknown());
            }
            let cwd = std::fs::canonicalize(&record.cwd).map_err(|_| door::unknown())?;
            let identity = Identity {
                pid,
                start: state.start,
                session: record.session_id,
                job: record.job_id,
                cwd: cwd.to_string_lossy().into(),
            };
            if !identity.live()
                || !chain
                    .iter()
                    .all(|(pid, state)| process(*pid).is_ok_and(|p| p == *state))
            {
                return Err(door::unknown());
            }
            let name = record
                .name
                .or(job.name)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "Claude session".into());
            return Ok(Some((
                identity,
                name.chars().filter(|c| !c.is_control()).take(120).collect(),
            )));
        }
        // A nested Claude process needs its own proof, even before its registry appears.
        if claude {
            return Ok(None);
        }
        if state.parent == pid {
            return Err(door::unknown());
        }
        pid = state.parent;
    }
    Err(door::unknown())
}

// Register before publishing the request, so even an exit during consent cannot be missed.
pub(super) fn watch(id: &Identity) -> std::io::Result<OwnedFd> {
    #[cfg(target_os = "macos")]
    let fd = {
        let raw = unsafe { libc::kqueue() };
        if raw < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        if unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let event = libc::kevent {
            ident: id.pid as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        if unsafe { libc::kevent(raw, &event, 1, std::ptr::null_mut(), 0, std::ptr::null()) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        fd
    };
    #[cfg(target_os = "linux")]
    let fd = {
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, id.pid, 0) as i32 };
        if raw < 0 {
            return Err(std::io::Error::last_os_error());
        }
        unsafe { OwnedFd::from_raw_fd(raw) }
    };
    if !id.live() {
        return Err(std::io::Error::other("Background process ended"));
    }
    let _ = fd.as_raw_fd();
    Ok(fd)
}

#[cfg(test)]
mod tests;
