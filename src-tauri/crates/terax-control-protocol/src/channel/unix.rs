use super::*;
use std::os::fd::AsRawFd;
use std::os::unix::{
    fs::{DirBuilderExt, MetadataExt},
    net::UnixStream,
};
use std::path::{Path, PathBuf};

/// Keep the same bounded connect behavior as the legacy TCP transport.
pub fn connect(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    use std::os::{
        fd::{FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    };
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as _;
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid socket path",
        ));
    }
    for (out, byte) in address.sun_path.iter_mut().zip(bytes) {
        *out = *byte as _;
    }
    #[cfg(target_os = "macos")]
    {
        address.sun_len = std::mem::size_of_val(&address) as u8;
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(true)?;
    let status = unsafe {
        libc::connect(
            stream.as_raw_fd(),
            (&address as *const libc::sockaddr_un).cast(),
            std::mem::size_of_val(&address) as _,
        )
    };
    if status != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINPROGRESS) {
            return Err(error);
        }
        let mut poll = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        let ms = timeout.as_millis().max(1).min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(&mut poll, 1, ms) };
        if ready < 0 {
            return Err(io::Error::last_os_error());
        }
        if ready == 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "control connect timed out",
            ));
        }
        let error: i32 = option(&stream, libc::SOL_SOCKET, libc::SO_ERROR)?;
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "unverified control peer")
}
pub fn path(port: u16) -> PathBuf {
    PathBuf::from(format!("/tmp/terax-control-{}", unsafe { libc::geteuid() }))
        .join(format!("{port}.sock"))
}
pub fn private_dir(path: &Path, create: bool) -> io::Result<()> {
    if create {
        match std::fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let m = std::fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o777 != 0o700 {
        return Err(denied());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Process {
    pub start: u64,
    pub parent: u32,
}
#[cfg(target_os = "macos")]
pub fn process(pid: u32) -> io::Result<Process> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let len = std::mem::size_of_val(&info) as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            len,
        )
    };
    if read != len || info.pbi_pid != pid || info.pbi_status == 5 {
        return Err(denied());
    }
    Ok(Process {
        start: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        parent: info.pbi_ppid,
    })
}
#[cfg(target_os = "linux")]
pub fn process(pid: u32) -> io::Result<Process> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let fields: Vec<_> = text
        .rsplit_once(')')
        .ok_or_else(denied)?
        .1
        .split_whitespace()
        .collect();
    if matches!(fields.first(), Some(&"Z") | Some(&"X")) {
        return Err(denied());
    }
    Ok(Process {
        start: fields
            .get(19)
            .and_then(|v| v.parse().ok())
            .ok_or_else(denied)?,
        parent: fields
            .get(1)
            .and_then(|v| v.parse().ok())
            .ok_or_else(denied)?,
    })
}
fn option<T: Copy>(socket: &UnixStream, level: i32, name: i32) -> io::Result<T> {
    let mut value: T = unsafe { std::mem::zeroed() };
    let mut size = std::mem::size_of::<T>() as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            level,
            name,
            (&mut value as *mut T).cast(),
            &mut size,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if size as usize != std::mem::size_of::<T>() {
        return Err(denied());
    }
    Ok(value)
}
#[derive(Debug)]
struct Peer {
    pid: u32,
    start: u64,
    #[cfg(target_os = "macos")]
    audit: [u32; 8],
    #[cfg(target_os = "linux")]
    lifetime: std::os::fd::OwnedFd,
}
impl Peer {
    fn capture(socket: &UnixStream) -> io::Result<Self> {
        #[cfg(target_os = "macos")]
        let pid = {
            let pid: libc::pid_t = option(socket, 0, libc::LOCAL_PEERPID)?;
            let mut uid = 0;
            let mut gid = 0;
            if unsafe { libc::getpeereid(socket.as_raw_fd(), &mut uid, &mut gid) } != 0
                || uid != unsafe { libc::geteuid() }
                || pid <= 1
            {
                return Err(denied());
            }
            pid as u32
        };
        #[cfg(target_os = "linux")]
        let pid = {
            let cred: libc::ucred = option(socket, libc::SOL_SOCKET, libc::SO_PEERCRED)?;
            if cred.uid != unsafe { libc::geteuid() } || cred.pid <= 1 {
                return Err(denied());
            }
            cred.pid as u32
        };
        #[cfg(target_os = "macos")]
        let audit: [u32; 8] = option(socket, 0, libc::LOCAL_PEERTOKEN)?;
        #[cfg(target_os = "macos")]
        if audit[5] != pid {
            return Err(denied());
        }
        #[cfg(target_os = "linux")]
        let lifetime = {
            use std::os::fd::FromRawFd;
            // SO_PEERPIDFD (Linux 6.5): pin the connection's original peer,
            // including when it exited before accept. Unsupported kernels refuse.
            let fd: i32 = option(socket, libc::SOL_SOCKET, libc::SO_PEERPIDFD)?;
            if fd < 0 {
                return Err(denied());
            }
            unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }
        };
        let peer = Self {
            pid,
            start: process(pid)?.start,
            #[cfg(target_os = "macos")]
            audit,
            #[cfg(target_os = "linux")]
            lifetime,
        };
        peer.alive()?;
        Ok(peer)
    }
    fn alive(&self) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        {
            #[link(name = "proc")]
            unsafe extern "C" {
                fn proc_pidpath_audittoken(
                    token: *mut [u32; 8],
                    buf: *mut libc::c_void,
                    size: u32,
                ) -> i32;
            }
            let mut token = self.audit;
            let mut path = [0u8; 4096];
            // This API checks the audit token's PID generation in the kernel.
            if unsafe {
                proc_pidpath_audittoken(&mut token, path.as_mut_ptr().cast(), path.len() as u32)
            } <= 0
            {
                return Err(denied());
            }
        }
        #[cfg(target_os = "linux")]
        if unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.lifetime.as_raw_fd(),
                0,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        } != 0
        {
            return Err(denied());
        }
        Ok(())
    }
    fn identity(&self, request: &crate::ControlRequest) -> io::Result<()> {
        self.alive()?;
        if request.id.split_once('-').and_then(|(p, _)| p.parse().ok()) != Some(self.pid)
            || process(self.pid)?.start != self.start
        {
            return Err(denied());
        }
        Ok(())
    }
    fn verify(&self, request: &crate::ControlRequest) -> io::Result<()> {
        self.identity(request)?;
        for claim in [
            request.params.get("process"),
            request.params.get("payload").and_then(|p| p.get("process")),
        ]
        .into_iter()
        .flatten()
        {
            let claim: u32 = claim
                .as_u64()
                .and_then(|p| p.try_into().ok())
                .ok_or_else(denied)?;
            let mut pid = process(self.pid)?.parent;
            let mut matched = false;
            for _ in 0..64 {
                if pid <= 1 {
                    break;
                }
                if pid == claim {
                    matched = true;
                    break;
                }
                pid = process(pid)?.parent;
            }
            if !matched {
                return Err(denied());
            }
        }
        self.alive()?;
        if process(self.pid)?.start != self.start {
            return Err(denied());
        }
        Ok(())
    }
}

pub struct Socket {
    stream: UnixStream,
    peer: Option<Peer>,
}
impl Socket {
    pub fn accept(stream: UnixStream) -> io::Result<Self> {
        let peer = Peer::capture(&stream)?;
        Ok(Self {
            stream,
            peer: Some(peer),
        })
    }
    pub(super) fn client(stream: UnixStream) -> Self {
        Self { stream, peer: None }
    }
}
impl Read for Socket {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.stream.read(b)
    }
}
impl Write for Socket {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.stream.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}
impl Channel for Socket {
    fn wait_for_signal(&self, signal: &io::PipeReader, timeout: Duration) -> bool {
        let mut fds = [self.stream.as_raw_fd(), signal.as_raw_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let ms = deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_millis()
                .min(i32::MAX as u128);
            // Both descriptors are borrowed through this call. Peer death wins a tie.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms as i32) };
            if ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return ready > 0 && fds[0].revents == 0 && fds[1].revents & libc::POLLHUP != 0;
        }
    }
    fn read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.stream.set_read_timeout(t)
    }
    fn write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.stream.set_write_timeout(t)
    }
    fn write_shared(&self, b: &[u8]) -> io::Result<()> {
        (&self.stream).write_all(b)
    }
    fn peer_identity(&self, r: &crate::ControlRequest) -> io::Result<Option<PeerIdentity>> {
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        peer.identity(r)?;
        Ok(Some(PeerIdentity {
            pid: peer.pid,
            start: peer.start,
        }))
    }
    fn verify(&self, r: &crate::ControlRequest) -> io::Result<Option<PeerIdentity>> {
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        peer.verify(r)?;
        Ok(Some(PeerIdentity {
            pid: peer.pid,
            start: peer.start,
        }))
    }
    fn closed(&self) -> bool {
        if self.peer.as_ref().is_some_and(|p| {
            p.alive().is_err() || !process(p.pid).is_ok_and(|v| v.start == p.start)
        }) {
            return true;
        }
        let mut byte = 0u8;
        let result = unsafe {
            libc::recv(
                self.stream.as_raw_fd(),
                (&mut byte as *mut u8).cast(),
                1,
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        result == 0
            || (result < 0
                && !matches!(
                    io::Error::last_os_error().kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ))
    }
}

/// A strong connection-lifetime handle is required; older Linux kernels
/// retain TCP compatibility rather than accepting a PID-only Unix peer.
pub fn supported() -> bool {
    UnixStream::pair()
        .and_then(|(a, _b)| Peer::capture(&a))
        .is_ok()
}

pub struct Listener {
    listener: std::os::unix::net::UnixListener,
    path: PathBuf,
    inode: u64,
}
impl Listener {
    pub fn bind(port: u16) -> io::Result<Self> {
        let path = path(port);
        private_dir(path.parent().unwrap(), true)?;
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            use std::os::unix::fs::FileTypeExt;
            if !meta.file_type().is_socket() || meta.uid() != unsafe { libc::geteuid() } {
                return Err(denied());
            }
            // Owning this TCP port prevents another legitimate app instance
            // from using the matching Unix name. Remove only an abandoned socket.
            if connect(&path, Duration::from_millis(100))
                .is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused)
            {
                std::fs::remove_file(&path)?;
            }
        }
        let listener = std::os::unix::net::UnixListener::bind(&path)?;
        let inode = std::fs::symlink_metadata(&path)?.ino();
        Ok(Self {
            listener,
            path,
            inode,
        })
    }
    pub fn incoming(&self) -> std::os::unix::net::Incoming<'_> {
        self.listener.incoming()
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.ino() == self.inode) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> crate::ControlRequest {
        crate::ControlRequest {
            protocol: crate::PROTOCOL_VERSION,
            id: format!("{}-fixture", std::process::id()),
            token: "fixture-token".into(),
            method: "hook".into(),
            caller: Default::default(),
            params: serde_json::json!({"process":unsafe {libc::getppid()}}),
        }
    }
    #[test]
    fn socket_peer_claims_only_narrow_and_stale_generation_refuses() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut socket = Socket::accept(a).unwrap();
        let r = request();
        socket.verify(&r).unwrap();
        let mut forged = r.clone();
        forged.id = "1-forged".into();
        assert!(socket.verify(&forged).is_err());
        forged = r.clone();
        forged.params["process"] = serde_json::json!(std::process::id());
        assert!(
            socket.verify(&forged).is_err(),
            "peer itself is not its parent"
        );
        socket.peer.as_mut().unwrap().start ^= 1;
        assert!(
            socket.verify(&r).is_err(),
            "reused PID with another start is refused"
        );
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn socket_peer_audit_generation_cannot_name_another_process_lifetime() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut socket = Socket::accept(a).unwrap();
        socket.peer.as_mut().unwrap().audit[7] ^= 1;
        assert!(socket.verify(&request()).is_err());
    }
    #[test]
    fn peer_verification_cost() {
        let (a, _b) = UnixStream::pair().unwrap();
        let socket = Socket::accept(a).unwrap();
        let request = request();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            socket.verify(&request).unwrap();
        }
        eprintln!(
            "authenticated peer verification: {:?}/call (1000 calls)",
            start.elapsed() / 1000
        );
    }
    #[test]
    fn tcp_remains_legacy_even_with_a_claimed_pid() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let mut request = request();
        request.id = "legacy-id".into();
        assert_eq!(server.peer_identity(&request).unwrap(), None);
        assert_eq!(server.verify(&request).unwrap(), None);
        drop(client);
    }
    #[test]
    fn synthetic_peer_child() {
        let Some(path) = std::env::var_os("TERAX_SPIKE_175_SOCKET") else {
            return;
        };
        let mut socket = UnixStream::connect(path).unwrap();
        socket.write_all(b"ready").unwrap();
        let _ = socket.read(&mut [0]);
    }
    #[test]
    fn exited_peer_is_refused_even_while_server_holds_its_socket() {
        let dir =
            std::env::temp_dir().join(format!("terax-spike-175-ended-{}", std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("peer.sock");
        let listener = match std::os::unix::net::UnixListener::bind(&path) {
            Ok(v) => v,
            Err(e) => {
                std::fs::remove_dir(&dir).unwrap();
                panic!("Unix listener required for lifecycle test: {e}");
            }
        };
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "channel::unix::tests::synthetic_peer_child"])
            .env("TERAX_SPIKE_175_SOCKET", &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let (stream, _) = listener.accept().unwrap();
        let socket = Socket::accept(stream).unwrap();
        let mut request = request();
        request.id = format!("{}-child", child.id());
        request.params = serde_json::json!({});
        let valid = socket.verify(&request).is_ok();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(socket.verify(&request).is_err());
        drop(socket);
        drop(listener);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert!(valid);
    }
    #[test]
    fn private_directory_rejects_writable_or_linked_paths() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("terax-spike-175-dir-{}", std::process::id()));
        private_dir(&dir, true).unwrap();
        private_dir(&dir, false).unwrap();
        let link = dir.with_extension("link");
        symlink(&dir, &link).unwrap();
        assert!(private_dir(&link, false).is_err());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_dir(&dir, false).is_err());
        std::fs::remove_file(link).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    #[ignore = "manual comparison requires local TCP and Unix listeners"]
    fn hook_transport_comparison() {
        use std::io::{BufRead, BufReader};
        fn run(local: bool) -> Duration {
            let tcp = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = tcp.local_addr().unwrap();
            let unix = local.then(|| Listener::bind(address.port()).unwrap());
            let server = std::thread::spawn(move || {
                for _ in 0..100 {
                    let mut stream: Box<dyn Channel> = if let Some(listener) = &unix {
                        Box::new(
                            Socket::accept(listener.incoming().next().unwrap().unwrap()).unwrap(),
                        )
                    } else {
                        Box::new(tcp.accept().unwrap().0)
                    };
                    let mut line = String::new();
                    BufReader::new(&mut stream).read_line(&mut line).unwrap();
                    let request: crate::ControlRequest = serde_json::from_str(&line).unwrap();
                    stream.peer_identity(&request).unwrap();
                    assert_eq!(request.token, "fixture-token");
                    stream.verify(&request).unwrap();
                    stream.write_all(b"accepted\n").unwrap();
                }
            });
            let mut bytes = serde_json::to_vec(&request()).unwrap();
            bytes.push(b'\n');
            let start = std::time::Instant::now();
            for _ in 0..100 {
                let mut stream: Box<dyn Channel> = if local {
                    super::super::connect(&address, Duration::from_secs(2)).unwrap()
                } else {
                    Box::new(TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap())
                };
                stream.write_all(&bytes).unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                assert_eq!(line, "accepted\n");
            }
            let elapsed = start.elapsed() / 100;
            server.join().unwrap();
            elapsed
        }
        eprintln!("100 synthetic hook transport round trips: legacy TCP {:?}/call; verified Unix {:?}/call", run(false), run(true));
    }
}
