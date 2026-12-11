use std::ffi::OsString;
use std::io::{BufReader, IsTerminal, Read, Write};
use std::net::TcpStream;
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use terax_control_protocol::hook::{
    decision_output, is_decision_event, trim_payload, AgentName, HookParams, HookResult,
    DEFAULT_DECISION_SECS, MAX_DECISION_SECS, MAX_PAYLOAD_BYTES, MAX_STDIN_BYTES,
    NO_DECISION_OUTPUT,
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

/// Terax context a hook inherits from the shell that started the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookEnvironment {
    pub pane_id: u32,
    pub address: String,
    pub token: String,
    pub decision_secs: u32,
    pub wait_enabled: bool,
    pub debug: bool,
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
        })
    }
}

pub fn main(args: &[OsString]) -> ExitCode {
    let environment = HookEnvironment::from_lookup(|name| std::env::var(name).ok());
    let stdin: Box<dyn Read + Send> = if std::io::stdin().is_terminal() {
        Box::new(std::io::empty())
    } else {
        Box::new(std::io::stdin())
    };
    let mut stdout = std::io::stdout().lock();
    run(args, environment.as_ref(), stdin, &mut stdout);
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

fn deliver(
    args: &[OsString],
    environment: Option<&HookEnvironment>,
    stdin: Box<dyn Read + Send>,
) -> Result<String, String> {
    let environment = environment.ok_or("not inside a Terax pane")?;
    let (agent, event) = parse_args(args)?;

    let original = read_payload(stdin);
    let wait_secs = (environment.wait_enabled && is_decision_event(agent, &event))
        .then_some(environment.decision_secs);
    let params = HookParams {
        agent: agent.as_str().to_string(),
        event: event.clone(),
        payload: trim_payload(&original, MAX_PAYLOAD_BYTES),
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

    let request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: request_id(),
        token: endpoint.token,
        method: METHOD_HOOK.to_string(),
        params: serde_json::to_value(&params).map_err(|error| error.to_string())?,
        caller: CallerContext {
            pane_id: Some(environment.pane_id),
        },
    };
    let decision_wait = wait_secs.map(|secs| Duration::from_secs(u64::from(secs)));
    let response =
        exchange(&endpoint.address, &request, decision_wait).map_err(|error| error.message)?;
    if !response.ok {
        let reason = response
            .error
            .map_or_else(|| "rejected".to_string(), |error| error.code);
        return Err(format!("Terax rejected the hook: {reason}"));
    }
    let result: HookResult = serde_json::from_value(response.result.unwrap_or(Value::Null))
        .map_err(|error| format!("unreadable hook result: {error}"))?;
    Ok(result
        .decision
        .map(|decision| decision_output(agent, &event, &decision, &original).to_string())
        .unwrap_or_else(|| NO_DECISION_OUTPUT.to_string()))
}

/// One request in two phases: a short wait for the server's first answer, and
/// the long decision wait only once the server says it is holding the request.
fn exchange(
    address: &str,
    request: &ControlRequest,
    decision_wait: Option<Duration>,
) -> Result<ControlResponse, CliError> {
    let address = parse_loopback_address(address)?;
    let mut stream =
        TcpStream::connect_timeout(&address, OBSERVE_TIMEOUTS.connect).map_err(io_error)?;
    stream.set_read_timeout(Some(FIRST_RESPONSE)).ok();
    stream.set_write_timeout(Some(OBSERVE_TIMEOUTS.io)).ok();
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
        .set_read_timeout(Some(wait + DECISION_SLACK))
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
fn read_payload(mut stdin: Box<dyn Read + Send>) -> Value {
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
                if bytes.len() + read > MAX_STDIN_BYTES {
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
    let _ = finished.recv_timeout(STDIN_DEADLINE);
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
