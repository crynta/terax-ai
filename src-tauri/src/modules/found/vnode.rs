//! FSEvents can defer notifications for an open file until close. Use one
//! kernel event per active file per content window, then rearm before reading.
//! The cap leaves descriptors for PTYs even on hosts with a low soft limit.
use super::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;

const LIMIT: usize = 48;
type Files = Arc<Mutex<BTreeMap<usize, (PathBuf, fs::File)>>>;

pub(super) struct Streams {
    queue: Arc<OwnedFd>,
    files: Files,
    next: usize,
}

fn register(queue: &OwnedFd, change: libc::kevent) -> bool {
    // SAFETY: one input record and no output buffer.
    unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        ) == 0
    }
}

fn stop(trigger: bool) -> libc::kevent {
    libc::kevent {
        ident: 1,
        filter: libc::EVFILT_USER,
        flags: libc::EV_ADD | libc::EV_CLEAR,
        fflags: if trigger { libc::NOTE_TRIGGER } else { 0 },
        data: 0,
        udata: std::ptr::null_mut(),
    }
}

impl Streams {
    pub fn new(signal: Arc<Discovery>) -> Option<Self> {
        // SAFETY: kqueue returns a new descriptor on success.
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return None;
        }
        let queue = Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        // SAFETY: set close-on-exec on this owned descriptor.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0
            || !register(&queue, stop(false))
        {
            return None;
        }
        let files = Files::default();
        let receiver = queue.clone();
        let pending = files.clone();
        std::thread::Builder::new()
            .name("session writes".into())
            .spawn(move || loop {
                let mut out = std::mem::MaybeUninit::uninit();
                // SAFETY: kevent writes a single initialized record on success.
                let n = unsafe {
                    libc::kevent(
                        receiver.as_raw_fd(),
                        std::ptr::null(),
                        0,
                        out.as_mut_ptr(),
                        1,
                        std::ptr::null(),
                    )
                };
                if n < 0
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                {
                    continue;
                }
                if n != 1 {
                    break;
                }
                let event = unsafe { out.assume_init() };
                if event.filter == libc::EVFILT_USER {
                    break;
                }
                let file = pending.lock().unwrap().remove(&(event.udata as usize));
                if let Some((path, _)) = file {
                    if signal.pending().path(path) {
                        signal.dirty.notify_one();
                    }
                }
            })
            .ok()?;
        Some(Self {
            queue,
            files,
            next: 0,
        })
    }

    pub fn arm(&mut self, path: &Path) {
        let mut files = self.files.lock().unwrap();
        if files.values().any(|(p, _)| p == path) {
            return;
        }
        let Ok(file) = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        else {
            return;
        };
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return;
        }
        self.next = self.next.wrapping_add(1);
        let change = libc::kevent {
            ident: file.as_raw_fd() as usize,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME,
            data: 0,
            udata: self.next as *mut _,
        };
        if register(&self.queue, change) {
            if files.len() >= LIMIT {
                files.pop_first();
            }
            files.insert(self.next, (path.to_owned(), file));
        }
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        register(&self.queue, stop(true));
    }
}

#[test]
fn detects_repeated_writes_without_a_close() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state_5.sqlite-wal");
    let mut file = fs::File::create(&path).unwrap();
    let signal = Arc::new(Discovery::default());
    let mut streams = Streams::new(signal.clone()).unwrap();
    runtime().unwrap().block_on(async {
        for _ in 0..2 {
            streams.arm(&path);
            file.write_all(b"fixture").unwrap();
            tokio::time::timeout(Duration::from_secs(3), signal.dirty.notified())
                .await
                .unwrap();
            assert!(std::mem::take(&mut *signal.pending()).wal);
        }
    });
}
