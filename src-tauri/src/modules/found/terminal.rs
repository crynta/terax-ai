//! Resolve a terminal from kernel metadata only. Never inspect command
//! lines, which can contain prompts. Never launch an executable from a path.
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct App {
    pid: i32,
    start: (u64, u64),
}

fn info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut result = std::mem::MaybeUninit::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: libproc initializes one proc_bsdinfo when the byte count matches.
    unsafe {
        let n = libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            result.as_mut_ptr() as *mut _,
            size,
        );
        (n == size).then(|| result.assume_init())
    }
}

pub(super) fn executable(pid: i32) -> Option<std::path::PathBuf> {
    let mut bytes = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the length passed to libproc is the buffer capacity.
    let len = unsafe { libc::proc_pidpath(pid, bytes.as_mut_ptr().cast(), bytes.len() as u32) };
    if len <= 0 {
        return None;
    }
    Some(Path::new(std::ffi::OsStr::from_bytes(bytes.get(..len as usize)?)).to_owned())
}

impl App {
    pub fn parent(pid: u32) -> Option<Self> {
        let mut current = info(pid.try_into().ok()?)?;
        let initial = (current.pbi_start_tvsec, current.pbi_start_tvusec);
        for _ in 0..64 {
            let parent = current.pbi_ppid;
            if parent <= 1 {
                return None;
            }
            let owner = info(parent as i32)?;
            let start = (owner.pbi_start_tvsec, owner.pbi_start_tvusec);
            if start > (current.pbi_start_tvsec, current.pbi_start_tvusec) {
                return None;
            }
            let path = executable(parent as i32)?;
            if path.parent().is_some_and(|p| p.ends_with("Contents/MacOS"))
                && path
                    .ancestors()
                    .nth(3)?
                    .extension()
                    .is_some_and(|s| s == "app")
            {
                let again = info(pid as i32)?;
                if (again.pbi_start_tvsec, again.pbi_start_tvusec) != initial {
                    return None;
                }
                return Some(Self {
                    pid: parent as i32,
                    start,
                });
            }
            current = owner;
        }
        None
    }

    pub fn activate(&self) -> bool {
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
        else {
            return false;
        };
        info(self.pid).is_some_and(|p| (p.pbi_start_tvsec, p.pbi_start_tvusec) == self.start)
            && app.activateWithOptions(NSApplicationActivationOptions::empty())
    }
}

// A standalone Codex holds the writer lock itself. A shared daemon does
// not identify a terminal client, so never follow its launcher.
pub(super) fn writer_pid(lock: &Path) -> Option<u32> {
    unsafe extern "C" {
        fn proc_listpidspath(
            kind: u32,
            uid: u32,
            path: *const libc::c_char,
            flags: u32,
            buf: *mut libc::c_void,
            size: i32,
        ) -> i32;
    }
    const UID_ONLY: u32 = 4;
    const EXCLUDE_EVTONLY: u32 = 2;
    let path = CString::new(lock.as_os_str().as_bytes()).ok()?;
    let mut pids = [0i32; 2];
    // SAFETY: a NUL-terminated path, writable PID array, and byte length.
    let bytes = unsafe {
        proc_listpidspath(
            UID_ONLY,
            libc::geteuid(),
            path.as_ptr(),
            EXCLUDE_EVTONLY,
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as i32,
        )
    };
    let pid = pids[0];
    if bytes != std::mem::size_of::<i32>() as i32
        || pid <= 1
        || pid as u32
            == crate::modules::agent_events::DAEMON_PID.load(std::sync::atomic::Ordering::Relaxed)
        || executable(pid)?.file_name()? != "codex"
    {
        return None;
    }
    Some(pid as u32)
}
