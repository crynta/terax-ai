use crate::modules::pty::{PaneTarget, PtyState};
use crate::modules::workspace::{authorize_spawn_cwd, WorkspaceEnv, WorkspaceRegistry};
use portable_pty::CommandBuilder;
use std::net::IpAddr;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LaunchError {
    Host,
    Username,
    Port,
    Directory,
    MissingClient,
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Host => "Enter a host, alias or IP address without a username or port.",
            Self::Username => "Enter the SSH username separately.",
            Self::Port => "Choose a port from 1 to 65535.",
            Self::Directory => "Choose an authorized local directory.",
            Self::MissingClient => "Install the system OpenSSH client.",
        })
    }
}

pub(super) struct Destination<'a> {
    host: &'a str,
    username: Option<&'a str>,
    port: Option<NonZeroU16>,
}

enum LaunchKind {
    LocalShell,
    OpenSsh,
}

pub(super) struct Launch {
    pub(super) command: CommandBuilder,
    kind: LaunchKind,
}

pub(super) struct Origin {
    pub(super) id: u32,
    pub(super) token: u64,
    kind: LaunchKind,
}

impl Launch {
    pub(super) fn shell(command: CommandBuilder) -> Self {
        Self {
            command,
            kind: LaunchKind::LocalShell,
        }
    }

    pub(super) fn bind(self, id: u32, token: u64) -> (CommandBuilder, Origin) {
        (
            self.command,
            Origin {
                id,
                token,
                kind: self.kind,
            },
        )
    }
}

impl Origin {
    pub(super) fn local_target(
        &self,
        state: &PtyState,
        owner: &str,
        pane: u32,
    ) -> Option<PaneTarget> {
        if matches!(self.kind, LaunchKind::OpenSsh)
            || !state.hub.tokens().authorizes(owner, self.token)
        {
            return None;
        }
        state
            .pane_target(pane, Some(self.id))
            .filter(|target| target.owner.as_ref() == owner)
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn valid_host(host: &str) -> bool {
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    name.len() <= 253
        && name.split('.').any(|label| {
            let digits = label
                .strip_prefix("0x")
                .or_else(|| label.strip_prefix("0X"));
            match digits {
                Some(hex) => !hex.bytes().all(|c| c.is_ascii_hexdigit()),
                None => label.bytes().any(|c| c.is_ascii_alphabetic()),
            }
        })
        && name
            .split('.')
            .all(|label| label.len() <= 63 && valid_name(label) && !label.ends_with('-'))
}

impl<'a> Destination<'a> {
    pub(super) fn new(
        host: &'a str,
        username: Option<&'a str>,
        port: Option<u16>,
    ) -> Result<Self, LaunchError> {
        if !valid_host(host) {
            return Err(LaunchError::Host);
        }
        if username.is_some_and(|user| user.len() > 255 || !valid_name(user)) {
            return Err(LaunchError::Username);
        }
        let port = port
            .map(|p| NonZeroU16::new(p).ok_or(LaunchError::Port))
            .transpose()?;
        Ok(Self {
            host,
            username,
            port,
        })
    }

    pub(super) fn command(
        &self,
        registry: &WorkspaceRegistry,
        cwd: &Path,
    ) -> Result<Launch, LaunchError> {
        #[cfg(windows)]
        let client = system_directory()?.join("OpenSSH").join("ssh.exe");
        #[cfg(unix)]
        let client = PathBuf::from("/usr/bin/ssh");
        self.build(registry, cwd, &client)
    }

    fn build(
        &self,
        registry: &WorkspaceRegistry,
        cwd: &Path,
        client: &Path,
    ) -> Result<Launch, LaunchError> {
        if !client.is_absolute() || !client.is_file() {
            return Err(LaunchError::MissingClient);
        }
        let path = cwd
            .to_str()
            .filter(|s| cwd.is_absolute() && s.trim() == *s)
            .ok_or(LaunchError::Directory)?;
        let cwd = authorize_spawn_cwd(registry, Some(path), &WorkspaceEnv::Local)
            .ok()
            .flatten()
            .ok_or(LaunchError::Directory)?;
        let mut cmd = CommandBuilder::new(client);
        cmd.env_clear();
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("SSH_ASKPASS_REQUIRE", "never");
        #[cfg(unix)]
        cmd.env("PATH", "/usr/bin:/bin");
        #[cfg(windows)]
        {
            let directory = system_directory()?;
            cmd.env(
                "SystemRoot",
                directory.parent().ok_or(LaunchError::MissingClient)?,
            );
            cmd.env("PATH", directory);
        }

        cmd.args([
            "-a",
            "-x",
            "-S",
            "none",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "IdentityAgent=none",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "RemoteCommand=none",
            "-o",
            "ForkAfterAuthentication=no",
        ]);
        if let Some(user) = self.username {
            cmd.args(["-l", user]);
        }
        if let Some(port) = self.port {
            cmd.arg("-p");
            cmd.arg(port.to_string());
        }
        cmd.args(["--", self.host]);
        Ok(Launch {
            command: cmd,
            kind: LaunchKind::OpenSsh,
        })
    }
}

#[cfg(windows)]
fn system_directory() -> Result<PathBuf, LaunchError> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(LaunchError::MissingClient);
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..len])))
}

#[cfg(test)]
#[path = "launch_tests.rs"]
pub(super) mod tests;
