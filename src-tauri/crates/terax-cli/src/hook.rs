use std::ffi::OsString;
use std::io::{BufReader, IsTerminal, Read, Write};
#[cfg(test)]
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use terax_control_protocol::hook::{
    decision_output, is_decision_event, trim_payload, AgentName, HookParams, HookResult,
    StatusReport, DEFAULT_DECISION_SECS, MAX_DECISION_SECS, MAX_PAYLOAD_BYTES, MAX_STDIN_BYTES,
    NO_DECISION_OUTPUT, STATUS_EVENT,
};
use terax_control_protocol::{
    CallerContext, ControlDescriptor, ControlRequest, ControlResponse, METHOD_HOOK,
    PROTOCOL_VERSION,
};

use crate::{
    io_error, parse_loopback_address, read_response, request_id, validate_endpoint, write_request,
    CliError, Timeouts,
};

const STDIN_DEADLINE: Duration = Duration::from_secs(2);
const OBSERVE_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_millis(1000),
    io: Duration::from_millis(2000),
};
/// How long the server may take to answer before the hook gives up. A request
/// that waits for a decision answers this first, so a dead or foreign endpoint
/// never costs more than this.
const FIRST_RESPONSE: Duration = Duration::from_secs(2);
/// Slack beyond the wait the server was told about, so the server's own
/// timeout answer arrives before the socket read gives up.
const DECISION_SLACK: Duration = Duration::from_secs(10);
const MAX_EVENT_NAME: usize = 64;
/// More than one runs only while somebody tries two at once.
const MAX_RUNNING: usize = 4;
// The status line runs several times a second and Claude waits for it.
const MAX_STATUS_BYTES: usize = 256 * 1024;
const STATUS_STDIN_DEADLINE: Duration = Duration::from_millis(500);
const STATUS_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_millis(250),
    io: Duration::from_millis(500),
};

/// Terax context a hook inherits from the shell that started the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookEnvironment {
    pub pane_id: u32,
    pub address: String,
    pub token: String,
    pub decision_secs: u32,
    pub wait_enabled: bool,
    pub debug: bool,
    /// Where the running Terax of this build says how to reach it. Claude can
    /// keep a session going after the Terax that started it has closed.
    pub bridge: Option<PathBuf>,
}

impl HookEnvironment {
    /// `None` when this process is not inside a Terax pane, which makes the
    /// hook inert in every other terminal.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let pane_id = get("TERAX_PANE_ID")?.trim().parse::<u32>().ok()?;
        let address = get("TERAX_CONTROL_ADDR").filter(|value| !value.is_empty())?;
        let token = get("TERAX_CONTROL_TOKEN").filter(|value| !value.is_empty())?;
        let decision_secs = get("TERAX_HOOK_TIMEOUT")
            .and_then(|value| value.trim().parse::<u32>().ok())
            .map_or(DEFAULT_DECISION_SECS, |secs| {
                secs.clamp(1, MAX_DECISION_SECS)
            });
        Some(Self {
            pane_id,
            address,
            token,
            decision_secs,
            wait_enabled: get("TERAX_HOOK_WAIT").as_deref() != Some("0"),
            debug: get("TERAX_HOOK_DEBUG").is_some_and(|value| !value.is_empty() && value != "0"),
            bridge: None,
        })
    }
}

pub fn main(args: &[OsString]) -> ExitCode {
    let mut environment = HookEnvironment::from_lookup(|name| std::env::var(name).ok());
    if let Some(environment) = &mut environment {
        environment.bridge = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.canonicalize().ok()?.parent()?.to_owned()));
    }
    let stdin: Box<dyn Read + Send> = if std::io::stdin().is_terminal() {
        Box::new(std::io::empty())
    } else {
        Box::new(std::io::stdin())
    };
    if args.first().is_some_and(|s| s == "claude") && args.get(1).is_some_and(|s| s == STATUS_EVENT)
    {
        // Prints nothing, whatever happens: stdout is Claude's status line.
        if std::env::var_os("TERAX_WORKER_FILE").is_none()
            && std::env::var_os("TERAX_MANAGED_WORKER").is_none()
        {
            status(environment.as_ref(), stdin);
        }
        return ExitCode::SUCCESS;
    }
    let mut stdout = std::io::stdout().lock();
    if args.first().is_some_and(|s| s == "claude") && args.get(1).is_some_and(|s| s == "wait") {
        if std::env::var_os("TERAX_WORKER_FILE").is_some()
            || std::env::var_os("TERAX_MANAGED_WORKER").is_some()
        {
            return ExitCode::SUCCESS;
        }
        return wake_exit(
            deliver(args, environment.as_ref(), stdin).ok(),
            &mut std::io::stderr(),
        );
    }
    if let Some(path) = std::env::var_os("TERAX_WORKER_FILE") {
        // Never fall back to inherited pane credentials, even on a failed lookup.
        let output = worker(args, std::path::Path::new(&path), stdin)
            .unwrap_or_else(|| serde_json::json!({}));
        let _ = writeln!(stdout, "{output}");
    } else if std::env::var_os("TERAX_MANAGED_WORKER").is_some() {
        // Only the command injected by our private settings handles this worker.
        let _ = writeln!(stdout, "{{}}");
    } else {
        run(args, environment.as_ref(), stdin, &mut stdout);
    }
    ExitCode::SUCCESS
}

/// Sends the numbers of one status line run. Nothing to report, no Terax and
/// no answer all end the same way: quietly.
fn status(environment: Option<&HookEnvironment>, stdin: Box<dyn Read + Send>) -> Option<()> {
    let environment = environment?;
    let input = read_bounded(stdin, MAX_STATUS_BYTES, STATUS_STDIN_DEADLINE);
    let params = HookParams {
        agent: AgentName::Claude.as_str().into(),
        event: STATUS_EVENT.into(),
        payload: serde_json::to_value(StatusReport::from_claude(&input)?).ok()?,
        wait_secs: None,
    };
    let endpoint = validate_endpoint(
        ControlDescriptor {
            protocol: PROTOCOL_VERSION,
            address: environment.address.clone(),
            token: environment.token.clone(),
            pid: 0,
            app_version: String::new(),
        },
        false,
    )
    .ok()?;
    let request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: request_id(),
        token: endpoint.token,
        method: METHOD_HOOK.into(),
        params: serde_json::to_value(&params).ok()?,
        caller: CallerContext {
            pane_id: Some(environment.pane_id),
        },
    };
    // Terax checks the live peer, so stay until it has answered.
    send(
        environment,
        &endpoint.address,
        request,
        &STATUS_TIMEOUTS,
        STATUS_TIMEOUTS.io,
        None,
    )
    .ok()?;
    Some(())
}

fn wake_exit(text: Option<String>, err: &mut dyn Write) -> ExitCode {
    if let Some(text) = text.filter(|s| s.starts_with("[Terax ") && s.len() <= 33 * 1024) {
        if writeln!(err, "{text}").and_then(|_| err.flush()).is_ok() {
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

/// Delivers one agent hook to Terax and prints what the agent expects on
/// stdout. Never fails the agent: every problem degrades to `{}`.
pub fn run(
    args: &[OsString],
    environment: Option<&HookEnvironment>,
    stdin: Box<dyn Read + Send>,
    out: &mut dyn Write,
) {
    let output = deliver(args, environment, stdin).unwrap_or_else(|reason| {
        if environment.is_some_and(|environment| environment.debug) {
            eprintln!("terax hook: {reason}");
        }
        NO_DECISION_OUTPUT.to_string()
    });
    let _ = writeln!(out, "{output}");
    let _ = out.flush();
}

fn worker(args: &[OsString], path: &std::path::Path, stdin: Box<dyn Read + Send>) -> Option<Value> {
    let (agent, event) = parse_args(args).ok()?;
    if agent != AgentName::Claude {
        return None;
    }
    let original = read_payload(stdin);
    let read =
        |file: &std::path::Path| serde_json::from_slice::<Value>(&std::fs::read(file).ok()?).ok();
    let launch = read(path)?;
    let initial = event == "UserPromptSubmit"
        && original["prompt"] == launch["marker"]
        && launch["marker"].is_string();
    let withheld = || serde_json::json!({"decision":"block","reason":"Terax could not verify this launch. The task was withheld. Check Agents before retrying."});
    let confirmed = if initial {
        // The hook can run before --bg reports a sandbox failure. Wait outside
        // the host, then verify the worker again in case Stop raced the launch.
        let dir = path.parent()?;
        let receipt = dir.join("receipt.json");
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        while !receipt.exists() {
            if !path.is_file() || !dir.parent()?.join("endpoint.json").is_file() {
                return Some(withheld());
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }
        read(&receipt).is_some_and(|r| {
            r["id"].as_str().is_some_and(|id| {
                id.len() == 8
                    && id.bytes().all(|b| b.is_ascii_hexdigit())
                    && original["session_id"]
                        .as_str()
                        .is_some_and(|sid| sid.starts_with(id))
            })
        })
    } else {
        true
    };
    let event = if confirmed {
        event.as_str()
    } else {
        "LaunchWithheld"
    };
    let mut payload = trim_payload(&original, MAX_PAYLOAD_BYTES);
    if original.get("tool_input") != payload.get("tool_input") {
        payload["tool_input_cut"] = Value::Bool(true);
    }
    for field in ["prompt", "last_assistant_message"] {
        if let Some(text) = original[field].as_str() {
            let mut value = terax_control_protocol::hook::truncate_str(text, 33 * 1024);
            if field == "last_assistant_message" && text.len() > 33 * 1024 {
                if let Some(ending) = terax_control_protocol::hook::last_sentence(text) {
                    value.push('\n');
                    value.push_str(&ending);
                }
            }
            payload[field] = Value::String(value);
        }
    }
    if event == "StopFailure"
        && payload["last_assistant_message"]
            .as_str()
            .is_none_or(str::is_empty)
        && payload.is_object()
    {
        if let Some(reason) = original["error_details"]
            .as_str()
            .or_else(|| original["error"].as_str())
        {
            payload["last_assistant_message"] =
                Value::String(terax_control_protocol::hook::truncate_str(reason, 1024));
        }
    }
    #[cfg(unix)]
    if payload.is_object() {
        payload["process"] = Value::from(unsafe { libc::getppid() });
    }
    let request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: request_id(),
        token: launch["token"].as_str()?.into(),
        method: "worker_hook".into(),
        caller: CallerContext::default(),
        params: serde_json::json!({"agent":launch["agent"],"event":event,"payload":payload}),
    };
    let wait =
        (event == "PermissionRequest").then(|| Duration::from_secs(DEFAULT_DECISION_SECS.into()));
    let response = (|| {
        let descriptor = read(&path.parent()?.parent()?.join("endpoint.json"))?;
        let endpoint = validate_endpoint(
            ControlDescriptor {
                protocol: PROTOCOL_VERSION,
                address: descriptor["address"].as_str()?.into(),
                token: launch["token"].as_str()?.into(),
                pid: u32::try_from(descriptor["pid"].as_u64()?).ok()?,
                app_version: String::new(),
            },
            true,
        )
        .ok()?;
        exchange(&endpoint.address, &request, wait).ok()
    })();
    if !confirmed {
        return Some(withheld());
    }
    if response.is_none() && matches!(event, "Stop" | "StopFailure" | "SessionEnd") {
        if let Err(e) = save_final(path.parent()?, &request) {
            eprintln!("terax hook: could not save final event: {e}");
        }
    }
    let output = response
        .filter(|r| r.ok && r.error.is_none())
        .and_then(|r| r.result)
        .filter(Value::is_object);
    if initial {
        // A private launch file alone cannot authorize a task after a failed
        // start, cancellation or disconnect. Keep explicit provider denials.
        return Some(match output {
            Some(value) if value.as_object().is_some_and(|o| o.is_empty()) => {
                serde_json::json!({"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":launch["prompt"]}})
            }
            Some(value) if value["decision"] == "block" => value,
            _ => withheld(),
        });
    }
    Some(output.unwrap_or_else(|| serde_json::json!({})))
}

fn save_final(dir: &std::path::Path, request: &ControlRequest) -> std::io::Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let count = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("final-"))
        .take(64)
        .count();
    if count >= 64 {
        return Err(std::io::Error::other("worker event queue full"));
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let payload = &request.params["payload"];
    let data = serde_json::json!({"id":request.id,"params":{
        "agent":request.params["agent"],"event":request.params["event"],
        "payload":{"session_id":payload["session_id"],"process":payload["process"],"reason":payload["reason"],"stop_hook_active":payload["stop_hook_active"],
        "last_assistant_message":payload["last_assistant_message"]}
    }});
    serde_json::to_writer(&mut file, &data)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(dir.join(format!("final-{timestamp:020}-{}.json", request.id)))?;
    Ok(())
}

fn deliver(
    args: &[OsString],
    environment: Option<&HookEnvironment>,
    stdin: Box<dyn Read + Send>,
) -> Result<String, String> {
    let environment = environment.ok_or("not inside a Terax pane")?;
    let (agent, event) = parse_args(args)?;
    let wake = agent == AgentName::Claude && event == "wait";

    let original = read_payload(stdin);
    let wait_secs = (environment.wait_enabled && is_decision_event(agent, &event))
        .then_some(environment.decision_secs);
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut payload = if wake {
        serde_json::json!({})
    } else {
        trim_payload(&original, MAX_PAYLOAD_BYTES)
    };
    #[cfg(unix)]
    if payload.is_object() {
        payload["process"] = Value::from(unsafe { libc::getppid() });
        if agent == AgentName::Claude {
            payload["terax_rewake"] = Value::Bool(args.get(2).is_some_and(|arg| arg == "--rewake"));
        }
        if event == "UserPromptSubmit" {
            if let Some(text) = original["prompt"].as_str().filter(|s| {
                (s.starts_with("[Terax ")
                    || s.starts_with(terax_control_protocol::hook::REWAKE_PREFIX))
                    && s.len() <= 36 * 1024
            }) {
                payload["prompt"] = Value::String(text.into());
            }
        }
    }
    let params = HookParams {
        agent: agent.as_str().to_string(),
        event: event.clone(),
        payload,
        wait_secs,
    };

    let endpoint = validate_endpoint(
        ControlDescriptor {
            protocol: PROTOCOL_VERSION,
            address: environment.address.clone(),
            token: environment.token.clone(),
            pid: 0,
            app_version: String::new(),
        },
        false,
    )
    .map_err(|error| error.message)?;

    let mut request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: request_id(),
        token: endpoint.token,
        method: METHOD_HOOK.to_string(),
        params: serde_json::to_value(&params).map_err(|error| error.to_string())?,
        caller: CallerContext {
            pane_id: Some(environment.pane_id),
        },
    };
    if wake {
        if original["hook_event_name"] != "Stop" || !original["agent_id"].is_null() {
            return Err("not a lead stop".into());
        }
        request.method = "agent_mcp".into();
        request.params = serde_json::json!({
            "tool":"claude_wait", "session":original["session_id"],
            "process":request.params["payload"]["process"]
        });
        drop(original);
        let timeout = Duration::from_secs(terax_control_protocol::hook::REWAKE_SECS - 30);
        return exchange(&endpoint.address, &request, Some(timeout))
            .ok()
            .filter(|r| r.ok && r.error.is_none())
            .and_then(|r| r.result)
            .and_then(|v| v["wake"].as_str().map(str::to_owned))
            .ok_or_else(|| "no wake".into());
    }
    let decision_wait = wait_secs.map(|secs| Duration::from_secs(u64::from(secs)));
    let response = send(
        environment,
        &endpoint.address,
        request,
        &OBSERVE_TIMEOUTS,
        FIRST_RESPONSE,
        decision_wait,
    )
    .map_err(|error| error.message)?;
    if !response.ok {
        let reason = response
            .error
            .map_or_else(|| "rejected".to_string(), |error| error.code);
        return Err(format!("Terax rejected the hook: {reason}"));
    }
    if agent == AgentName::Claude && event == "Stop" {
        if let Some(reason) = response.result.as_ref().and_then(|v| v["block"].as_str()) {
            return Ok(serde_json::json!({"decision":"block","reason":reason}).to_string());
        }
    }
    let result: HookResult = serde_json::from_value(response.result.unwrap_or(Value::Null))
        .map_err(|error| format!("unreadable hook result: {error}"))?;
    Ok(result
        .decision
        .map(|decision| decision_output(agent, &event, &decision, &original).to_string())
        .unwrap_or_else(|| NO_DECISION_OUTPUT.to_string()))
}

/// Sends to the Terax that opened the pane. When that one is gone, or no longer
/// knows the pane, the running Terax decides where the session is now. It
/// verifies this process itself: the old pane is not even mentioned.
fn send(
    environment: &HookEnvironment,
    address: &str,
    mut request: ControlRequest,
    timeouts: &Timeouts,
    first_response: Duration,
    decision_wait: Option<Duration>,
) -> Result<ControlResponse, CliError> {
    let mut last = exchange_within(address, &request, timeouts, first_response, decision_wait);
    let unknown = |r: &ControlResponse| r.error.as_ref().is_some_and(|e| e.code == "unauthorized");
    if last.as_ref().is_ok_and(|r| !unknown(r)) || request.params["agent"] != "claude" {
        return last;
    }
    let same = last.is_ok();
    let Some(bridge) = &environment.bridge else {
        return last;
    };
    let running = crate::mcp::running(bridge);
    // A Terax that did not answer may still have understood.
    for endpoint in running
        .into_iter()
        .filter(|e| same || e.address != address)
        .take(MAX_RUNNING)
    {
        request.id = request_id();
        request.token = endpoint.token;
        request.caller = CallerContext::default();
        let answer = exchange_within(
            &endpoint.address,
            &request,
            timeouts,
            first_response,
            decision_wait,
        );
        let accepted = answer.as_ref().is_ok_and(|r| {
            r.ok && r
                .result
                .as_ref()
                .is_some_and(|result| result["accepted"] == true)
        });
        last = answer.or(last);
        if accepted {
            break;
        }
    }
    last
}

/// One request in two phases: a short wait for the server's first answer, and
/// the long decision wait only once the server says it is holding the request.
fn exchange(
    address: &str,
    request: &ControlRequest,
    decision_wait: Option<Duration>,
) -> Result<ControlResponse, CliError> {
    exchange_within(
        address,
        request,
        &OBSERVE_TIMEOUTS,
        FIRST_RESPONSE,
        decision_wait,
    )
}

fn exchange_within(
    address: &str,
    request: &ControlRequest,
    timeouts: &Timeouts,
    first_response: Duration,
    decision_wait: Option<Duration>,
) -> Result<ControlResponse, CliError> {
    let address = parse_loopback_address(address)?;
    let mut stream =
        terax_control_protocol::channel::connect(&address, timeouts.connect).map_err(io_error)?;
    stream.read_timeout(Some(first_response)).ok();
    stream.write_timeout(Some(timeouts.io)).ok();
    write_request(&mut stream, request)?;

    let mut reader = BufReader::new(stream);
    let first = read_response(&mut reader, request)?;
    let held = first.ok
        && first
            .result
            .as_ref()
            .and_then(|result| result.get("held"))
            .and_then(Value::as_bool)
            == Some(true);
    let Some(wait) = decision_wait.filter(|_| held) else {
        return Ok(first);
    };
    reader
        .get_ref()
        .read_timeout(Some(wait + DECISION_SLACK))
        .ok();
    read_response(&mut reader, request)
}

fn parse_args(args: &[OsString]) -> Result<(AgentName, String), String> {
    let agent = args
        .first()
        .and_then(|value| value.to_str())
        .and_then(AgentName::parse)
        .ok_or("unknown agent")?;
    let event = args
        .get(1)
        .and_then(|value| value.to_str())
        .filter(|value| {
            !value.is_empty()
                && value.len() <= MAX_EVENT_NAME
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
        .ok_or("invalid event name")?;
    Ok((agent, event.to_string()))
}

/// The hook's JSON input, or `Null` when it is missing, malformed or too big.
/// Parsing starts as soon as a complete object has arrived, so an agent that
/// keeps stdin open does not stall the hook.
fn read_payload(stdin: Box<dyn Read + Send>) -> Value {
    read_bounded(stdin, MAX_STDIN_BYTES, STDIN_DEADLINE)
}

fn read_bounded(mut stdin: Box<dyn Read + Send>, max: usize, deadline: Duration) -> Value {
    let buffer = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (done, finished) = mpsc::channel::<()>();
    let shared = Arc::clone(&buffer);
    let spawned = thread::Builder::new()
        .name("terax-hook-stdin".into())
        .spawn(move || {
            let mut chunk = [0u8; 16 * 1024];
            loop {
                let read = match stdin.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => read,
                };
                let mut bytes = shared.lock().unwrap_or_else(|poison| poison.into_inner());
                if bytes.len() + read > max {
                    break;
                }
                bytes.extend_from_slice(&chunk[..read]);
                if looks_complete(&bytes) {
                    break;
                }
            }
            let _ = done.send(());
        });
    if spawned.is_err() {
        return Value::Null;
    }
    let _ = finished.recv_timeout(deadline);
    let bytes = buffer.lock().unwrap_or_else(|poison| poison.into_inner());
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

fn looks_complete(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|last| bytes[last] == b'}' && serde_json::from_slice::<Value>(bytes).is_ok())
}

#[cfg(test)]
#[path = "tests/hook.rs"]
mod tests;
