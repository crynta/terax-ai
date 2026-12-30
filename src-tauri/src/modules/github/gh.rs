//! Runs `gh` without a shell, bounded in time and size.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use super::{Github, GithubProblem, GithubRepo, Result};
use crate::modules::fs::supersede::Ticket;
use crate::modules::git::inherited_git_env_to_strip;
use crate::modules::lsp::env::{resolve_binary, server_env_overlay};
use crate::modules::proc::capture::{run_with_cancellation, Captured, Limits};
use crate::modules::proc::hide_console;

const TIMEOUT: Duration = Duration::from_secs(30);
const ANSWER_BYTES: usize = 8 * 1024 * 1024;
const ERROR_BYTES: usize = 16 * 1024;
const MESSAGE_CHARS: usize = 240;

/// No questions, no colours, no pager, no other repository than the one named.
const QUIET: &[(&str, &str)] = &[
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
    ("GH_TELEMETRY", "0"),
    ("GH_PAGER", ""),
    ("PAGER", ""),
    ("NO_COLOR", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
];
const REMOVED: &[&str] = &["GH_REPO", "GH_DEBUG", "GH_FORCE_TTY", "CLICOLOR_FORCE"];

pub struct Answer {
    pub bytes: Vec<u8>,
    pub cut: bool,
}

impl Github {
    fn program(&self) -> Result<PathBuf> {
        #[cfg(test)]
        if let Some(program) = &self.program {
            return Ok(program.clone());
        }
        resolve_binary("gh").ok_or(GithubProblem::NoGh)
    }

    /// The oldest question of a kind stops when a newer one is asked.
    pub(super) fn ask(&self, kind: &str) -> Ticket {
        self.asked.begin(kind)
    }

    pub(super) fn run(
        &self,
        host: &str,
        folder: Option<&Path>,
        args: &[String],
        ticket: Option<&Ticket>,
    ) -> Result<Answer> {
        self.run_with_input(host, folder, args, ticket, None)
    }

    pub(super) fn run_with_input(
        &self,
        host: &str,
        folder: Option<&Path>,
        args: &[String],
        ticket: Option<&Ticket>,
        input: Option<Vec<u8>>,
    ) -> Result<Answer> {
        let mut command = Command::new(self.program()?);
        let overlay = server_env_overlay();
        command
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(folder.map_or_else(std::env::temp_dir, Path::to_path_buf))
            .envs(overlay.iter());
        let names = std::env::vars_os()
            .map(|(name, _)| name)
            .chain(overlay.keys().map(OsString::from));
        for name in inherited_git_env_to_strip(names) {
            command.env_remove(name);
        }
        for name in REMOVED {
            command.env_remove(name);
        }
        command.envs(QUIET.iter().copied());
        hide_console(&mut command);

        let stopped = || ticket.is_some_and(Ticket::is_superseded);
        let limits = Limits {
            stdout: ANSWER_BYTES,
            stderr: ERROR_BYTES,
            stop_on_stdout_cap: true,
        };
        let out = run_with_cancellation(&mut command, TIMEOUT, limits, input, Some(&stopped))
            .map_err(|error| match error.kind() {
                _ if stopped() => GithubProblem::Dropped,
                std::io::ErrorKind::NotFound => GithubProblem::NoGh,
                _ => GithubProblem::failed(error.to_string()),
            })?;
        if out.timed_out {
            return Err(GithubProblem::Offline);
        }
        if out.exit_code != Some(0) && !out.stdout_truncated {
            return Err(problem(host, &out));
        }
        Ok(Answer {
            bytes: out.stdout,
            cut: out.stdout_truncated,
        })
    }

    /// One question to the GraphQL API. Values travel as variables, never as
    /// part of the query.
    pub(super) fn query(
        &self,
        host: &str,
        query: &str,
        variables: &[(&str, Variable<'_>)],
        ticket: Option<&Ticket>,
    ) -> Result<Value> {
        let mut args = strings(["api", "graphql", "--hostname", host, "-f"]);
        args.push(format!("query={query}"));
        for (name, value) in variables {
            match value {
                Variable::Text(text) => args.extend(["-f".into(), format!("{name}={text}")]),
                Variable::Number(number) => args.extend(["-F".into(), format!("{name}={number}")]),
            }
        }
        let answer = self.run(host, None, &args, ticket)?;
        let mut value: Value = parse(&answer)?;
        Ok(value["data"].take())
    }
}

pub enum Variable<'a> {
    Text(&'a str),
    Number(u32),
}

pub fn strings<const N: usize>(args: [&str; N]) -> Vec<String> {
    args.map(str::to_owned).to_vec()
}

pub fn parse(answer: &Answer) -> Result<Value> {
    if answer.cut {
        return Err(GithubProblem::failed(
            "GitHub sent more than Terax can show.",
        ));
    }
    serde_json::from_slice(&answer.bytes)
        .map_err(|_| GithubProblem::failed("GitHub sent an answer Terax cannot read."))
}

/// The value for `--repo`.
pub fn full_name(repo: &GithubRepo) -> String {
    format!("{}/{}/{}", repo.host, repo.owner, repo.name)
}

fn problem(host: &str, out: &Captured) -> GithubProblem {
    let text = String::from_utf8_lossy(&out.stderr);
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if out.exit_code == Some(4) || has(&["HTTP 401", "gh auth login"]) {
        return GithubProblem::SignedOut { host: host.into() };
    }
    if has(&["HTTP 404", "Could not resolve to"]) {
        return GithubProblem::NotFound;
    }
    if has(&[
        "error connecting to",
        "dial tcp",
        "no such host",
        "i/o timeout",
        "TLS handshake timeout",
    ]) {
        return GithubProblem::Offline;
    }
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("gh stopped without a reason.");
    let line = line.strip_prefix("gh: ").unwrap_or(line);
    GithubProblem::failed(line.chars().take(MESSAGE_CHARS).collect::<String>())
}
