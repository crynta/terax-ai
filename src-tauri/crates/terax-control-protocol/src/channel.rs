//! Local transport. TCP deliberately retains its legacy, unverified-peer status.
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Produced only after kernel peer and lifetime validation, never from JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerIdentity {
    pid: u32,
    start: u64,
}
impl PeerIdentity {
    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn start(&self) -> u64 {
        self.start
    }
}

pub trait Channel: Read + Write {
    #[cfg(unix)]
    fn wait_for_signal(&self, _signal: &io::PipeReader, _timeout: Duration) -> bool {
        false
    }
    fn read_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
    fn write_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
    fn write_shared(&self, bytes: &[u8]) -> io::Result<()>;
    fn closed(&self) -> bool;
    fn peer_identity(&self, request: &crate::ControlRequest) -> io::Result<Option<PeerIdentity>>;
    fn verify(&self, request: &crate::ControlRequest) -> io::Result<Option<PeerIdentity>>;
}
impl Channel for TcpStream {
    fn read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(t)
    }
    fn write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.set_write_timeout(t)
    }
    fn write_shared(&self, b: &[u8]) -> io::Result<()> {
        (&*self).write_all(b)
    }
    fn peer_identity(&self, _: &crate::ControlRequest) -> io::Result<Option<PeerIdentity>> {
        Ok(None)
    }
    fn verify(&self, _: &crate::ControlRequest) -> io::Result<Option<PeerIdentity>> {
        Ok(None)
    }
    fn closed(&self) -> bool {
        if self.set_nonblocking(true).is_err() {
            return true;
        }
        let result = self.peek(&mut [0]);
        let _ = self.set_nonblocking(false);
        !matches!(result, Ok(1))
            && !result.is_err_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                )
            })
    }
}

pub fn connect(address: &SocketAddr, timeout: Duration) -> io::Result<Box<dyn Channel>> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let path = unix::path(address.port());
        if unix::private_dir(path.parent().unwrap(), false).is_ok() {
            match unix::connect(&path, timeout) {
                Ok(stream) => return Ok(Box::new(unix::Socket::client(stream))),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(Box::new(TcpStream::connect_timeout(address, timeout)?))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod unix;
