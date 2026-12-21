use std::path::{Path, PathBuf};
use std::time::Duration;

use terax_control_protocol::hook::AgentName;

use super::{find, Style};
use crate::modules::{
    proc::capture::{Captured, Limits},
    workspace::WorkspaceEnv,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Issue {
    Absent,
    Cancelled,
    Unsupported,
    Unavailable,
    TimedOut,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    pub(crate) version: [u32; 3],
    pub(crate) model_option: Result<(), Issue>,
}

pub(crate) struct Observation<Id> {
    pub(crate) image: Id,
    pub(crate) stdout_eof: bool,
    pub(crate) stderr_eof: bool,
    pub(crate) capture: Captured,
}

fn output(capture: &Captured) -> Result<&str, Issue> {
    if capture.exit_code != Some(0) {
        return Err(Issue::Unavailable);
    }
    std::str::from_utf8(&capture.stdout).map_err(|_| Issue::Unknown)
}

fn version(style: Style, stdout: &str) -> Option<[u32; 3]> {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    let line = line.strip_suffix('\r').unwrap_or(line);
    let number = match style {
        Style::Claude => line.strip_suffix(" (Claude Code)")?,
        Style::Codex => line.strip_prefix("codex-cli ")?,
        Style::Gemini => return None,
    };
    let mut parts = number.split('.');
    let mut value = [0; 3];
    for part in &mut value {
        let digits = parts.next()?;
        if (digits.len() > 1 && digits.starts_with('0'))
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *part = digits.parse().ok()?;
    }
    parts.next().is_none().then_some(value)
}

fn model_option(style: Style, help: &str) -> Result<(), Issue> {
    let declaration = match style {
        Style::Codex => "  -m, --model <MODEL>",
        Style::Claude => "  --model <model>",
        Style::Gemini => return Err(Issue::Unsupported),
    };
    let mut lines = help.lines();
    if lines.any(|line| line == "Options:") {
        for line in lines {
            if !line.is_empty() && !line.starts_with(' ') {
                break;
            }
            if line
                .strip_prefix(declaration)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with("  "))
            {
                return Ok(());
            }
        }
    }
    Err(Issue::Unknown)
}

pub(crate) fn probe<Id: Eq>(
    agent: AgentName,
    workspace: &WorkspaceEnv,
    resolve: impl FnOnce(&str) -> Result<(PathBuf, Id), Issue>,
    mut capture: impl FnMut(&Path, &str, Duration, Limits) -> Result<Observation<Id>, Issue>,
) -> Result<Installed, Issue> {
    if workspace.is_wsl() {
        return Err(Issue::Unsupported);
    }
    let spec = find(agent.as_str()).map_err(|_| Issue::Unsupported)?;
    if spec.style == Style::Gemini {
        return Err(Issue::Unsupported);
    }
    let (binary, image) = resolve(spec.agent)?;
    #[cfg(windows)]
    if !matches!(binary.components().next(), Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(Issue::Unsupported);
    }
    let name = binary.file_name().and_then(|name| name.to_str());
    let expected = format!("{}{}", spec.agent, std::env::consts::EXE_SUFFIX);
    if !binary.is_absolute() || name != Some(expected.as_str()) {
        return Err(Issue::Unsupported);
    }
    let mut read = |flag: &str, stdout| {
        let limits = Limits {
            stdout,
            stderr: 1024,
            stop_on_stdout_cap: true,
        };
        let observed = capture(&binary, flag, Duration::from_secs(2), limits)?;
        if observed.image != image {
            return Err(Issue::Unavailable);
        }
        let reply = observed.capture;
        if reply.timed_out {
            return Err(Issue::TimedOut);
        }
        if !observed.stdout_eof
            || !observed.stderr_eof
            || reply.stdout_truncated
            || reply.stderr_truncated
            || reply.stdout.len() > limits.stdout
            || reply.stderr.len() > limits.stderr
        {
            return Err(Issue::Unavailable);
        }
        Ok(reply)
    };
    let banner = read("--version", 256)?;
    let version = version(spec.style, output(&banner)?).ok_or(Issue::Unknown)?;
    let help = read("--help", 32 * 1024)?;
    let model_option = output(&help).and_then(|text| model_option(spec.style, text));
    Ok(Installed {
        version,
        model_option,
    })
}
