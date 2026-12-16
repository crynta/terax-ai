use std::io;
use std::process::{Command, ExitStatus};
use std::sync::Arc;
#[cfg(unix)]
use std::sync::Mutex;

use shared_child::SharedChild;

pub(crate) struct ProcessGroup {
    pub(crate) child: Arc<SharedChild>,
    #[cfg(unix)]
    reaped: Mutex<bool>,
    #[cfg(windows)]
    job: super::job::ProcessJob,
}

impl ProcessGroup {
    pub(crate) fn spawn(cmd: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            Ok(Self {
                child: Arc::new(SharedChild::spawn(cmd)?),
                reaped: Mutex::new(false),
            })
        }
        #[cfg(windows)]
        {
            let (child, job) = super::job::ProcessJob::spawn(cmd)?;
            Ok(Self {
                child: Arc::new(child),
                job,
            })
        }
    }

    #[cfg(unix)]
    pub(crate) fn has_exited(&self, blocking: bool) -> io::Result<bool> {
        loop {
            // Darwin leaves siginfo untouched if WNOHANG finds no exit.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let options = libc::WEXITED | libc::WNOWAIT | if blocking { 0 } else { libc::WNOHANG };
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.child.id() as libc::id_t,
                    &mut info,
                    options,
                )
            };
            if result == 0 {
                return Ok(info.si_signo == libc::SIGCHLD);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    pub(crate) fn kill(&self) {
        #[cfg(unix)]
        {
            let reaped = self.reaped.lock().unwrap();
            if !*reaped {
                self.signal_group();
            }
        }
        #[cfg(windows)]
        self.job.terminate();
    }

    #[cfg(unix)]
    fn signal_group(&self) {
        let pid = self.child.id() as libc::pid_t;
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
            // The root can have left its original process group.
            libc::kill(pid, libc::SIGKILL);
        }
    }

    // Hold the leader's PID through group cleanup and serialize cleanup with
    // explicit kill so no signal can reach a reused PID after the wait.
    pub(crate) fn finish(&self) -> io::Result<ExitStatus> {
        #[cfg(unix)]
        {
            let mut reaped = self.reaped.lock().unwrap();
            if !*reaped {
                self.signal_group();
                *reaped = true;
            }
            self.child.wait()
        }
        #[cfg(windows)]
        {
            self.kill();
            self.child.wait()
        }
    }
}
