use super::WorkspaceRegistry;
use crate::modules::workspace::{authorize_spawn_cwd, WorkspaceEnv};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use portable_pty::CommandBuilder;
use std::ffi::OsString;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

const NO_CLIENT: &str = "Install the system OpenSSH client.";
const NO_HOME: &str = "SSH requires an authorized local home directory.";

// OpenSSH takes the first value for these settings, before reading user config.
const OPTIONS: &[&str] = &[
    "-oStrictHostKeyChecking=yes",
    "-oVerifyHostKeyDNS=no",
    "-oKnownHostsCommand=none",
    "-oUpdateHostKeys=no",
    "-oCheckHostIP=no",
    "-oBatchMode=yes",
    "-oPreferredAuthentications=publickey",
    "-oIdentityAgent=SSH_AUTH_SOCK",
    "-oAddKeysToAgent=no",
    "-oForwardAgent=no",
    "-oForwardX11=no",
    "-oClearAllForwardings=yes",
    "-oTunnel=no",
    "-oProxyCommand=none",
    "-oControlMaster=no",
    "-oControlPath=none",
    "-oControlPersist=no",
    "-oPermitLocalCommand=no",
    "-oEscapeChar=none",
    "-oRemoteCommand=none",
    "-oForkAfterAuthentication=no",
    "-oStdinNull=no",
    "-oConnectTimeout=15",
    "-oConnectionAttempts=1",
    "-oServerAliveInterval=30",
    "-oServerAliveCountMax=3",
    "-oLogLevel=ERROR",
];

#[derive(Clone)]
pub(super) struct Destination(String);

impl Destination {
    pub(super) fn new(host: String) -> Result<Self, String> {
        if host.parse::<IpAddr>().is_err() && !valid_name(&host) {
            return Err(
                "Enter an SSH alias, host or IP address without a username or port.".into(),
            );
        }
        Ok(Self(host))
    }

    pub(super) fn terminal(
        &self,
        registry: &WorkspaceRegistry,
        root: &str,
    ) -> Result<CommandBuilder, String> {
        Client::system(registry)?.terminal(self, root)
    }
}

fn valid_name(host: &str) -> bool {
    let name = host.strip_suffix('.').unwrap_or(host);
    name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        })
        // Reject abbreviated, octal and hexadecimal forms that resolvers can treat as IPv4.
        && name.split('.').any(|label| {
            match label.strip_prefix("0x").or_else(|| label.strip_prefix("0X")) {
                Some(hex) => !hex.bytes().all(|c| c.is_ascii_hexdigit()),
                None => label.bytes().any(|c| c.is_ascii_alphabetic()),
            }
        })
}

pub(super) fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn login(root: &str) -> Result<String, String> {
    if !root.starts_with('/') || root.contains('\\') || root.chars().any(char::is_control) {
        return Err("Choose an absolute remote folder.".into());
    }
    const PATH: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    let encoded = utf8_percent_encode(root, PATH);
    Ok(format!(
        r#"cd {} && printf '\033]7;file://remote%s\007' '{encoded}' && exec "$SHELL" -il"#,
        quote(root)
    ))
}

struct Client {
    program: PathBuf,
    cwd: PathBuf,
    env: Vec<(&'static str, OsString)>,
}

impl Client {
    fn system(registry: &WorkspaceRegistry) -> Result<Self, String> {
        let home = dirs::home_dir().ok_or(NO_HOME)?;
        let client = Self::local(registry, &home, std::env::var_os("SSH_AUTH_SOCK"))?;
        if !client.program.is_file() {
            return Err(NO_CLIENT.into());
        }
        Ok(client)
    }

    fn local(
        registry: &WorkspaceRegistry,
        home: &Path,
        agent: Option<OsString>,
    ) -> Result<Self, String> {
        let path = home
            .to_str()
            .filter(|s| home.is_absolute() && s.trim() == *s);
        let cwd = authorize_spawn_cwd(registry, path, &WorkspaceEnv::Local)
            .ok()
            .flatten()
            .ok_or(NO_HOME)?;
        let mut env = vec![("SSH_ASKPASS_REQUIRE", OsString::from("never"))];
        if let Some(socket) = agent.filter(|s| Path::new(s).is_absolute()) {
            env.push(("SSH_AUTH_SOCK", socket));
        }

        #[cfg(unix)]
        let program = {
            env.push(("PATH", "/usr/bin:/bin".into()));
            PathBuf::from("/usr/bin/ssh")
        };
        #[cfg(windows)]
        let program = {
            let dir = system_directory()?;
            env.push(("SystemRoot", dir.parent().ok_or(NO_CLIENT)?.into()));
            env.push(("PATH", dir.clone().into()));
            dir.join("OpenSSH").join("ssh.exe")
        };
        Ok(Self { program, cwd, env })
    }

    fn terminal(self, dest: &Destination, root: &str) -> Result<CommandBuilder, String> {
        let mut cmd = CommandBuilder::new(self.program);
        cmd.env_clear();
        for (key, value) in self.env {
            cmd.env(key, value);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.cwd(self.cwd);
        cmd.args(OPTIONS);
        cmd.args(["-tt", "-oSessionType=default", "--", &dest.0]);
        if !root.is_empty() {
            cmd.arg(login(root)?);
        }
        Ok(cmd)
    }
}

#[cfg(windows)]
fn system_directory() -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(NO_CLIENT.into());
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..len])))
}

#[cfg(test)]
mod tests;
