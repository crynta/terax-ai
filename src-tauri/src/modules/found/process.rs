use super::*;

// Claude records lstart in UTC. Never use a PID alone as proof of identity.
#[derive(Clone, PartialEq)]
pub(super) struct Identity {
    pub parent: u32,
    start: String,
    #[cfg(target_os = "linux")]
    ticks: Option<String>,
}
impl Identity {
    pub fn matches(&self, start: &str) -> bool {
        #[cfg(target_os = "linux")]
        if self.ticks.as_deref() == Some(start) {
            return true;
        }
        #[cfg(windows)]
        if let Ok(date) = chrono::DateTime::parse_from_rfc3339(start) {
            return date.timestamp_millis().to_string() == self.start;
        }
        !start.is_empty() && self.start.split_whitespace().eq(start.split_whitespace())
    }
}

#[cfg(unix)]
pub(super) fn identities(pids: &[u32]) -> BTreeMap<u32, Identity> {
    let mut result = BTreeMap::new();
    for chunk in pids.chunks(256) {
        let list = chunk
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let Ok(out) = std::process::Command::new("/bin/ps")
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .args(["-p", &list, "-o", "pid=,ppid=,stat=,lstart="])
            .output()
        else {
            continue;
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut fields = line.split_whitespace();
            let Some(pid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(parent) = fields.next().and_then(|s| s.parse().ok()) else {
                continue;
            };
            if fields.next().is_none_or(|s| s.starts_with('Z')) {
                continue;
            }
            let start = fields.collect::<Vec<_>>().join(" ");
            if !start.is_empty() {
                result.insert(
                    pid,
                    Identity {
                        parent,
                        start,
                        #[cfg(target_os = "linux")]
                        ticks: fs::read_to_string(format!("/proc/{pid}/stat"))
                            .ok()
                            .and_then(|s| {
                                Some(s.rsplit_once(')')?.1.split_whitespace().nth(19)?.into())
                            }),
                    },
                );
            }
        }
    }
    result
}

#[cfg(windows)]
pub(super) fn identities(pids: &[u32]) -> BTreeMap<u32, Identity> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    pids.iter()
        .copied()
        .filter_map(|pid| {
            // SAFETY: the four outputs are distinct and the handle is closed on every path.
            unsafe {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if handle.is_null() {
                    return None;
                }
                let mut times = [FILETIME::default(); 4];
                let ok = GetProcessTimes(
                    handle,
                    &mut times[0],
                    &mut times[1],
                    &mut times[2],
                    &mut times[3],
                );
                CloseHandle(handle);
                if ok == 0 || times[1].dwHighDateTime != 0 || times[1].dwLowDateTime != 0 {
                    return None;
                }
                let ticks =
                    (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime);
                let start = (ticks / 10000).checked_sub(11644473600000)?.to_string();
                Some((pid, Identity { parent: 0, start }))
            }
        })
        .collect()
}
