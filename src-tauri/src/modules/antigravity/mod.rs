use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::modules::proc::capture::{run_with_cancellation, Limits};

mod tests;

const LIMITS: Limits = Limits {
    stdout: 128 * 1024,
    stderr: 16 * 1024,
    stop_on_stdout_cap: true,
};

#[derive(Debug, PartialEq)]
pub struct Quotas {
    pub observed_at: SystemTime,
    pub groups: Vec<Group>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Group {
    pub name: String,
    pub buckets: Vec<Bucket>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(try_from = "WireBucket")]
pub struct Bucket {
    pub id: String,
    pub window: Option<String>,
    pub remaining: Option<Remaining>,
    pub reset_at: Option<OffsetDateTime>,
    pub disabled: Option<bool>,
}

#[derive(Debug, PartialEq)]
pub enum Remaining {
    Percent(f64),
    Count(u64),
}

#[derive(Debug, PartialEq)]
pub enum Error {
    InvalidContext,
    MissingCli,
    Unavailable,
    Malformed,
    TooLarge,
    TimedOut,
    Cancelled,
}

#[derive(Deserialize)]
struct WireBucket {
    id: String,
    window: Option<String>,
    remaining_amount: Option<u64>,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
    disabled: Option<bool>,
}

fn invalid_label(label: &str) -> bool {
    label.trim().is_empty() || label.chars().any(char::is_control)
}

impl TryFrom<WireBucket> for Bucket {
    type Error = &'static str;

    fn try_from(raw: WireBucket) -> Result<Self, Self::Error> {
        if invalid_label(&raw.id) || raw.window.as_deref().is_some_and(invalid_label) {
            return Err("invalid bucket");
        }
        let remaining = match (raw.remaining_amount, raw.remaining_fraction) {
            (Some(count), None) => Some(Remaining::Count(count)),
            (None, Some(f)) if (0.0..=1.0).contains(&f) => Some(Remaining::Percent(f * 100.0)),
            (None, None) => None,
            _ => return Err("invalid balance"),
        };
        let reset_at = raw
            .reset_time
            .map(|s| OffsetDateTime::parse(&s, &Rfc3339))
            .transpose()
            .map_err(|_| "invalid reset time")?;
        Ok(Self {
            id: raw.id,
            window: raw.window,
            remaining,
            reset_at,
            disabled: raw.disabled,
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Quotas, Error> {
    #[derive(Deserialize)]
    struct Response {
        status: String,
        num_turns: u64,
        command: Usage,
    }

    #[derive(Deserialize)]
    struct Usage {
        name: String,
        data: Data,
    }

    #[derive(Deserialize)]
    struct Data {
        groups: Vec<Group>,
    }

    let response: Response = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
    let groups = response.command.data.groups;
    if response.status != "SUCCESS"
        || response.num_turns != 0
        || response.command.name != "usage"
        || groups.iter().any(|g| invalid_label(&g.name))
    {
        return Err(Error::Malformed);
    }
    Ok(Quotas {
        observed_at: SystemTime::now(),
        groups,
    })
}

pub fn usage(
    executable: &Path,
    profile: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<Quotas, Error> {
    run(executable, profile, cancelled, Duration::from_secs(10))
}

fn run(
    executable: &Path,
    profile: &Path,
    cancelled: &dyn Fn() -> bool,
    timeout: Duration,
) -> Result<Quotas, Error> {
    if cancelled() {
        return Err(Error::Cancelled);
    }
    if !executable.is_absolute() || !profile.is_absolute() || !profile.is_dir() {
        return Err(Error::InvalidContext);
    }
    #[cfg(windows)]
    if !executable
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(Error::InvalidContext);
    }
    if !executable.try_exists().map_err(|_| Error::Unavailable)? {
        return Err(Error::MissingCli);
    }

    let cwd = tempfile::tempdir().map_err(|_| Error::Unavailable)?;
    let mut command = Command::new(executable);
    command
        .args(["usage", "--json"])
        .current_dir(cwd.path())
        .env_clear()
        .env("HOME", profile)
        .env("TMPDIR", cwd.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command
        .env(
            "SystemRoot",
            std::env::var_os("SystemRoot").ok_or(Error::InvalidContext)?,
        )
        .env("USERPROFILE", profile)
        .env("APPDATA", profile.join("AppData/Roaming"))
        .env("LOCALAPPDATA", profile.join("AppData/Local"))
        .env("TEMP", cwd.path())
        .env("TMP", cwd.path());

    let output = run_with_cancellation(&mut command, timeout, LIMITS, None, Some(cancelled))
        .map_err(|e| match e.kind() {
            io::ErrorKind::Interrupted => Error::Cancelled,
            _ => Error::Unavailable,
        })?;
    if output.timed_out {
        return Err(Error::TimedOut);
    }
    if output.stdout_truncated || output.stderr_truncated {
        return Err(Error::TooLarge);
    }
    if output.exit_code != Some(0) {
        return Err(Error::Unavailable);
    }
    parse(&output.stdout)
}
