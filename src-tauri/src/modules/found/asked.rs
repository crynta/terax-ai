//! The limits as the agent itself answers them, for somebody who has not sent
//! a message yet or wants them fresh. It is asked through its own command, so
//! Terax never sees how it is signed in, and no prompt is sent. The answer of
//! Claude is in a form nobody promised, so anything unexpected is no answer.
use super::*;
use crate::modules::proc::group::ProcessGroup;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use terax_control_protocol::hook::StatusReport;

const LIMIT: Duration = Duration::from_secs(20);
/// How long the program may take to end by itself after its answer.
const GRACE: Duration = Duration::from_secs(1);
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const FAILED: &str = "The limits could not be read.";

#[tauri::command]
#[specta::specta]
pub async fn agent_usage_ask(
    webview: Webview,
    provider: String,
) -> Result<Vec<FoundLimits>, String> {
    let app = main_window(&webview)?.clone();
    crate::modules::fs::blocking(move || {
        let binary = || crate::modules::lsp::env::resolve_binary(&provider).ok_or(FAILED);
        let wanted = || crate::modules::agent::status_line::chosen(&app);
        let limits = match provider.as_str() {
            "claude" if !wanted() => return Ok(vec![]),
            "claude" => claude(&binary()?).map(|report| {
                let discovery = &app.state::<StateStream>().found;
                report.map_or_else(Vec::new, |report| discovery.answered(&report, wanted))
            }),
            "codex" => codex(&binary()?),
            _ => None,
        };
        limits.ok_or_else(|| {
            log::warn!("{provider} did not tell its limits");
            FAILED.into()
        })
    })
    .await
}

/// None without an answer, and an empty one for an account without limits.
fn claude(binary: &Path) -> Option<Option<StatusReport>> {
    let mut cmd = command(binary);
    // Nothing of the person's own setup is needed for this, so nothing of it
    // is started, and no session is left behind.
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--setting-sources",
        "",
        "--tools",
        "",
    ]);
    let question = json!({
        "type":"control_request","request_id":"usage","request":{"subtype":"get_usage"}
    });
    ask(cmd, &[question], |line| {
        let response = &line["response"];
        if line["type"] != "control_response" || response["request_id"] != "usage" {
            return None;
        }
        let answer = &response["response"];
        Some(if response["subtype"] != "success" {
            None
        } else if answer["rate_limits_available"] == false {
            Some(None)
        } else {
            fetched::report(&answer["rate_limits"]).map(Some)
        })
    })
}

fn codex(binary: &Path) -> Option<Vec<FoundLimits>> {
    let mut cmd = command(binary);
    cmd.arg("app-server");
    let questions = [
        json!({"id":0,"method":"initialize","params":{"clientInfo":{
            "name":"terax","version":env!("CARGO_PKG_VERSION")}}}),
        json!({"method":"initialized"}),
        json!({"id":1,"method":"account/rateLimits/read"}),
    ];
    ask(cmd, &questions, |line| {
        (line["id"] == 1 && line.get("method").is_none())
            .then(|| codex::rollout::answered(line.get("result")?, millis(SystemTime::now())))
    })
}

fn command(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    let overlay = crate::modules::lsp::env::server_env_overlay();
    cmd.envs(overlay.iter());
    if let Some(home) = dirs::home_dir() {
        cmd.current_dir(home);
    }
    // It must not pass for the session of a pane.
    for name in std::env::vars_os()
        .map(|(name, _)| name)
        .chain(overlay.keys().map(Into::into))
        .filter(|name| name.to_string_lossy().starts_with("TERAX_"))
    {
        cmd.env_remove(name);
    }
    cmd.env_remove("CLAUDECODE");
    cmd
}

/// Writes the questions and reads lines until `pick` knows the answer. The
/// input stays open until then, because Codex leaves as soon as it closes.
fn ask<T: Send + 'static>(
    mut cmd: Command,
    questions: &[Value],
    pick: impl Fn(&Value) -> Option<Option<T>> + Send + 'static,
) -> Option<T> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let group = ProcessGroup::spawn(&mut cmd).ok()?;
    let answer = (|| {
        let mut stdin = group.child.take_stdin()?;
        let stdout = group.child.take_stdout()?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("agent limits".into())
            .spawn(move || {
                let answer = BufReader::new(stdout.take(MAX_BYTES))
                    .split(b'\n')
                    .map_while(Result::ok)
                    .filter_map(|line| serde_json::from_slice(&line).ok())
                    .find_map(|line| pick(&line))
                    .flatten();
                let _ = tx.send(answer);
            })
            .ok()?;
        for question in questions {
            writeln!(stdin, "{question}").ok()?;
        }
        rx.recv_timeout(LIMIT).ok()?
    })();
    if answer.is_some() {
        let end = Instant::now() + GRACE;
        while Instant::now() < end && running(&group) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = group.finish();
    answer
}

/// Without collecting the exit on Unix, so that `finish` cannot meet a stranger
/// who got the same process id.
fn running(group: &ProcessGroup) -> bool {
    #[cfg(unix)]
    return matches!(group.has_exited(false), Ok(false));
    #[cfg(windows)]
    return matches!(group.child.try_wait(), Ok(None));
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A program that reads one line for every question, then says `lines`.
    fn program(questions: usize, lines: &[Value]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent");
        let mut text = String::from("#!/bin/sh\n");
        text.push_str(&"read -r line\n".repeat(questions));
        text.push_str("echo 'not json'\n");
        for line in lines {
            text.push_str(&format!("echo '{line}'\n"));
        }
        // Stays until its input closes, like Codex.
        text.push_str("cat >/dev/null\n");
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        (dir, path)
    }

    fn reply(response: Value) -> Value {
        json!({"type":"control_response","response":{
            "subtype":"success","request_id":"usage","response":response}})
    }

    #[test]
    fn claude_answers_with_its_windows_or_that_it_has_none() {
        let good = json!({"rate_limits_available":true,"rate_limits":{
            "five_hour":{"utilization":0,"resets_at":null},
            "seven_day":{"utilization":21.4,"resets_at":"2026-12-30T21:00:00+00:00"},
            "seven_day_opus":null}});
        let (_dir, path) = program(1, &[json!({"type":"system"}), reply(good)]);
        let report = claude(&path).unwrap().unwrap();
        assert_eq!(report.five_hour.unwrap().resets_at, None);
        assert_eq!(report.seven_day.unwrap().used_percentage, 21.4);

        let none = json!({"rate_limits_available":false,"rate_limits":null});
        let (_dir, path) = program(1, &[reply(none)]);
        assert!(claude(&path).unwrap().is_none());
    }

    #[test]
    fn an_unexpected_answer_is_none() {
        let (_dir, path) = program(1, &[reply(json!({"rate_limits":"later"}))]);
        assert!(claude(&path).is_none());
        let refused = json!({"type":"control_response","response":{
            "subtype":"error","request_id":"usage","error":"unknown"}});
        let (_dir, path) = program(1, &[refused]);
        assert!(claude(&path).is_none());
        let (_dir, path) = program(3, &[json!({"id":1,"error":{"message":"signed out"}})]);
        assert!(codex(&path).is_none());
        assert!(codex(Path::new("/missing/agent")).is_none());
    }

    #[test]
    fn codex_answers_every_limit_with_its_own_first() {
        let window = |used: f64, minutes: u64| json!({"usedPercent":used,"windowDurationMins":minutes,"resetsAt":4_000_000_000_i64});
        let limit = |id: &str| json!({"limitId":id,"primary":window(88.6, 300),"secondary":window(61.0, 10080)});
        let result = json!({"rateLimits":limit("codex"),
            "rateLimitsByLimitId":{"astra":limit("astra"),"codex":limit("codex")}});
        let (_dir, path) = program(
            3,
            &[json!({"id":0,"result":{}}), json!({"id":1,"result":result})],
        );
        let limits = codex(&path).unwrap();
        assert_eq!(
            limits.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
            ["codex", "astra"]
        );
        let first = &limits[0].windows[0];
        assert_eq!((first.minutes, first.used_percent), (300, 89.0));
        assert_eq!(first.resets_at, Some(4_000_000_000_000));
    }
}
