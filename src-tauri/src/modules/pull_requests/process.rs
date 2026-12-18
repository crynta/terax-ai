use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::process::{Command, Stdio};
use std::time::Instant;

use serde::de::DeserializeOwned;
use tokio::sync::watch;

use crate::modules::git::{
    self,
    utils::{authorized_repo_root, ResolvedGitDirectory},
};
use crate::modules::proc::{
    self,
    capture::{self, Captured, Limits},
};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

use super::types::{PullRequestContext, PullRequestErrorKind as Error, Result};

const ENV: &[(&str, &str)] = &[
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_PAGER", "cat"),
    ("PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("CLICOLOR_FORCE", ""),
    ("GH_FORCE_TTY", ""),
    ("GH_DEBUG", ""),
    ("DEBUG", ""),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
    ("GH_TELEMETRY", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", ""),
    ("SSH_ASKPASS", ""),
    ("GCM_INTERACTIVE", "Never"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_PAGER", "cat"),
    ("GIT_NO_LAZY_FETCH", "1"),
];

const STATUS_ONLY: Limits = Limits {
    stdout: 0,
    stderr: 0,
    stop_on_stdout_cap: false,
};

const LIMITS: Limits = Limits {
    stdout: 4 * 1024 * 1024,
    stderr: 0,
    stop_on_stdout_cap: true,
};

#[derive(Debug)]
pub(super) struct Gh {
    binary: OsString,
    path: Option<OsString>,
}

impl Gh {
    pub fn new(binary: impl Into<OsString>, path: Option<OsString>) -> Self {
        Self {
            binary: binary.into(),
            path,
        }
    }

    #[cfg(unix)]
    pub fn resolve() -> Self {
        use crate::modules::lsp::env::{resolve_binary, server_env_overlay};
        let path = server_env_overlay().get("PATH").map(OsString::from);
        Self::new(resolve_binary("gh").unwrap_or_else(|| "gh".into()), path)
    }
}

pub(super) struct Cli<'a> {
    pub repo: ResolvedGitDirectory,
    pub cancelled: &'a watch::Receiver<bool>,
    pub gh: Gh,
    pub deadline: Instant,
}

impl<'a> Cli<'a> {
    pub fn open(
        registry: &WorkspaceRegistry,
        context: &PullRequestContext,
        cancelled: &'a watch::Receiver<bool>,
        gh: Gh,
        deadline: Instant,
    ) -> Result<Self> {
        let workspace = WorkspaceEnv::from_option(context.workspace.clone());
        #[cfg(windows)]
        if let WorkspaceEnv::Wsl { distro } = &workspace {
            crate::modules::workspace::validate_wsl_distro_name(distro)
                .map_err(|_| Error::InvalidInput)?;
        }
        #[cfg(not(windows))]
        if workspace.is_wsl() {
            return Err(Error::InvalidInput.into());
        }
        let authorize = |path| {
            authorized_repo_root(registry, path, &workspace).map_err(|_| Error::OutsideWorkspace)
        };
        let mut cli = Self {
            repo: authorize(&context.repo_root)?,
            cancelled,
            gh,
            deadline,
        };
        let root = cli.git(&["rev-parse", "--show-toplevel"])?;
        cli.repo = authorize(root.trim_end_matches(['\r', '\n']))?;
        Ok(cli)
    }

    fn command(&self, program: &OsStr) -> Result<Command> {
        let mut cmd = git::workspace_command(
            &self.repo.workspace,
            Some(&self.repo.git_path),
            program,
            ENV,
        )
        .map_err(|_| Error::InvalidInput)?;
        for name in git::inherited_git_env_to_strip(std::iter::empty()) {
            cmd.env_remove(name);
        }
        cmd.env_remove("GH_REPO");
        if let Some(path) = &self.gh.path {
            cmd.env("PATH", path);
        }
        proc::hide_console(&mut cmd);
        Ok(cmd)
    }

    fn run(
        &self,
        cmd: &mut Command,
        input: Option<Vec<u8>>,
        missing: Error,
        limits: Limits,
    ) -> Result<Captured> {
        cmd.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if limits.stdout == 0 {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(Stdio::null());
        let timeout = self
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or(Error::TimedOut)?;
        let output = capture::run_with_cancellation(
            cmd,
            timeout,
            limits,
            input,
            Some(&|| *self.cancelled.borrow()),
        )
        .map_err(|e| match e.kind() {
            ErrorKind::Interrupted => Error::Cancelled,
            ErrorKind::NotFound => missing,
            _ if missing == Error::Git => Error::Git,
            _ => Error::GhFailed,
        })?;
        if output.timed_out {
            return Err(Error::TimedOut.into());
        }
        if output.stdout_truncated {
            return Err(Error::TooLarge.into());
        }
        if self.repo.workspace.is_wsl() && output.exit_code == Some(127) {
            return Err(missing.into());
        }
        Ok(output)
    }

    fn git_command(&self, args: &[&str]) -> Result<Command> {
        let mut cmd = self.command(OsStr::new("git"))?;
        cmd.args(["--no-pager", "-c", "core.fsmonitor="]).args(args);
        Ok(cmd)
    }

    pub fn has_config(&self, key: &str, value: &str) -> Result<bool> {
        // Legacy Git always prints matching keys, even when they contain
        // credentials. Keep that stream out of the parent process.
        let mut cmd = self.git_command(&["config", "--get-regexp", key, value])?;
        match self.run(&mut cmd, None, Error::Git, STATUS_ONLY)?.exit_code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(Error::Git.into()),
        }
    }

    pub fn git(&self, args: &[&str]) -> Result<String> {
        let mut cmd = self.git_command(args)?;
        let output = self.run(&mut cmd, None, Error::Git, LIMITS)?;
        match output.exit_code {
            Some(0) => String::from_utf8(output.stdout).map_err(|_| Error::Git.into()),
            Some(1) if args.first() == Some(&"config") => Ok(String::new()),
            Some(1) if args.first() == Some(&"symbolic-ref") => Err(Error::DetachedHead.into()),
            _ => Err(Error::Git.into()),
        }
    }

    pub fn json<T: DeserializeOwned>(&self, args: &[&str], fields: &str) -> Result<T> {
        let mut cmd = self.command(&self.gh.binary)?;
        cmd.args(args).args(["--json", fields]);
        let output = self.run(&mut cmd, None, Error::Missing, LIMITS)?;
        match output.exit_code {
            Some(0) => (),
            Some(4) => return Err(Error::SignedOut.into()),
            Some(1 | 2) if args.first() == Some(&"auth") => return Err(Error::TooOld.into()),
            _ => return Err(Error::GhFailed.into()),
        }
        serde_json::from_slice(&output.stdout).map_err(|_| Error::InvalidJson.into())
    }

    pub fn graphql<T: DeserializeOwned>(
        &self,
        host: &str,
        args: &[&str],
        input: Option<serde_json::Value>,
    ) -> Result<T> {
        let mut cmd = self.command(&self.gh.binary)?;
        cmd.args(["api", "graphql", "--hostname", host]).args(args);
        let input = input.map(|v| {
            cmd.args(["--input", "-"]);
            v.to_string().into_bytes()
        });
        let output = self.run(&mut cmd, input, Error::Missing, LIMITS)?;
        match output.exit_code {
            Some(0) => {
                serde_json::from_slice(&output.stdout).map_err(|_| Error::InvalidJson.into())
            }
            Some(4) => Err(Error::SignedOut.into()),
            _ => Err(Error::GhFailed.into()),
        }
    }

    // gh pr create has no JSON mode. Discard its output at the source.
    pub fn create(&self, args: &[&str], body: String) -> Result<()> {
        let mut cmd = self.command(&self.gh.binary)?;
        cmd.args(["pr", "create"])
            .args(args)
            .args(["--body-file", "-"]);
        let output = self.run(
            &mut cmd,
            Some(body.into_bytes()),
            Error::Missing,
            STATUS_ONLY,
        )?;
        match output.exit_code {
            Some(0) => Ok(()),
            Some(4) => Err(Error::SignedOut.into()),
            _ => Err(Error::CreateUnconfirmed.into()),
        }
    }
}
