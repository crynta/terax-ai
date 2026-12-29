use super::*;
use terax_control_protocol::orchestration::CLAUDE_MODELS;

const INSTRUCTIONS: &str = "For help inside your own task, use your built-in sub-agents. \
    Use the registered terax MCP tools when the person asks for Terax or a separate agent, wants another provider, \
    or the work needs its own session that the person can follow and take over, or its own worktree. \
    Use agent_start to request a worker and agent_list to find existing agents. Terax verifies each call separately. \
    If the tools are missing, report that and ask the person to open the project in Terax and check Settings → Agents. \
    When work belongs in Terax, do not substitute built-in sub-agents, manual MCP requests or desktop automation. \
    A launch receipt only confirms the request. Report a worker result only after receiving it. \
    If delegation fails, report the failure and distinguish any work you did yourself.";
const UNCONFIRMED: &str =
    "No confirmed reply from Terax. Ask the person to check Agents before retrying. \
    Review setup in Settings → Agents and use only the registered terax MCP tools.";

fn tools(catalog: Option<Value>) -> Value {
    let string = json!({"type":"string"});
    let agent = json!({"type":"string","description":"Terax agent ID from start or list."});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":name,"description":description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
        })
    };
    let efforts = catalog
        .as_ref()
        .and_then(|r| r["claudeEfforts"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("unavailable");
    let models = catalog
        .as_ref()
        .and_then(|r| r["models"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("unavailable");
    let start = format!(
        "Delegate a task through Terax to a Claude Code (kind claude), Codex (kind codex), or Antigravity (kind antigravity) worker in this project. \
         Give a name and a complete task. The worker sees none of your conversation. \
         For parallel edits set worktree to a short new or existing task name. A new task starts at your commit without uncommitted changes. \
         Pass model and effort separately or omit them for CLI defaults. Claude accepts {} or a claude-* ID. \
         Claude effort choices: {efforts}. Codex model and effort catalog: {models}. \
         Workers start without network access and cannot exceed your permissions. \
         Follow the delivery guidance in the start response. Use agent_wait only if blocked. Do not poll.",
        CLAUDE_MODELS.join(", ")
    );
    json!([
        tool("agent_start",&start,json!({"kind":{"type":"string","enum":["claude","codex","antigravity"]},"name":string,"task":string,"worktree":{"type":["string","null"]},"model":string,"effort":string,"read_only":{"type":"boolean"}}),&["kind","name","task"]),
        tool("agent_send","Send a follow-up to your worker or a message to your lead. Busy workers may receive it at the next turn boundary. Sending is not proof of receipt. Background Claude leads retrieve queued worker results with agent_read.",json!({"agent":agent,"text":string}),&["agent","text"]),
        tool("agent_wait","Wait only if you cannot continue without the result. Returns on a result, a prompt for the person, an ending or a failed message. At most 50 seconds. Pass the last cursor as after. Do not poll after timeout.",json!({"agent":agent,"after":{"type":"integer","minimum":0},"seconds":{"type":"integer","minimum":1,"maximum":50}}),&["agent"]),
        tool("agent_read","Read the latest result. For a queued earlier preview use the turn reported by agent_list or agent_read.",json!({"agent":agent,"turn":{"type":"integer","minimum":1,"maximum":u32::MAX}}),&["agent"]),
        tool("agent_list","Find Terax agents and their IDs in this project. Excludes ended sessions. Use agent_start to delegate. Do not poll.",json!({}),&[]),
        tool("agent_flag","Call this before you end a turn if the person must decide or try something. Never for progress. Use needs_you for a decision, ready for review, clear to withdraw. One plain sentence, at most 140 characters. Once per turn. Workers notify their lead.",json!({"kind":{"type":"string","enum":["needs_you","ready","clear"]},"text":{"type":"string","maxLength":140}}),&["kind"]),
        tool("agent_stop","Stop one of your workers. Its children keep running.",json!({"agent":agent}),&["agent"])
    ])
}

fn private_file(path: &std::path::Path) -> Option<std::fs::File> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.read(true).open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = file.metadata().ok()?;
        if !m.is_file() || m.mode() & 0o777 != 0o600 || m.uid() != unsafe { libc::geteuid() } {
            return None;
        }
    }
    Some(file)
}

fn descriptor(path: &std::path::Path) -> Option<ControlDescriptor> {
    validate_endpoint(
        serde_json::from_reader(private_file(path)?.take(8192)).ok()?,
        true,
    )
    .ok()
}

/// Every running Terax that shares this folder. Each Terax build has its own.
pub(super) fn running(dir: &std::path::Path) -> Vec<ControlDescriptor> {
    let Ok(files) = std::fs::read_dir(dir) else {
        return vec![];
    };
    files
        .flatten()
        .filter_map(|f| {
            let name = f.file_name();
            let pid = name.to_str()?.strip_suffix(".json")?.parse::<u32>().ok()?;
            descriptor(&f.path()).filter(|d| d.pid == pid)
        })
        .collect()
}

fn caller_guidance(kind: Option<&str>, job: Option<&str>, session: Option<&str>) -> String {
    if kind == Some("codex") {
        return "caller_unknown: Terax could not verify this Codex call. Use the registered terax MCP tools in the active thread. Ask the person to open its local project in Terax and check Codex in Settings → Agents.".into();
    }
    if kind == Some("worker") {
        return "caller_unknown: Terax could not verify this worker call. Tell the lead and ask the person to check the worker in Agents.".into();
    }
    if kind == Some("claude") && job.is_some() {
        let command = job.and_then(|path| std::path::Path::new(path).file_name()?.to_str())
            .filter(|id| id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .zip(session.filter(|id| id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) {b == b'-'} else {b.is_ascii_hexdigit()})))
            .filter(|(job, session)| session.starts_with(job))
            .map(|(job, session)| format!("run `claude stop {job} && claude --resume {session}` in a Terax tab."))
            .unwrap_or_else(|| "stop the background job in Claude's agent view, then resume the same conversation in a Terax tab.".into());
        return format!("caller_unknown: Terax could not verify this background process. Keep its local project open in Terax to request the person's permission. Inherited credentials do not grant it. If verification still fails, ask the person to {command}");
    }
    "caller_unknown: Terax could not verify this call. Ask the person to check Settings → Agents and resume this conversation in a Terax tab.".into()
}

struct Server<'a> {
    kind: Option<&'a str>,
    dir: PathBuf,
}

struct Reply {
    value: Value,
    receipt: Option<Box<dyn Channel>>,
}

impl Reply {
    fn into_catalog(self) -> Option<Value> {
        (self.value.is_object() && self.value["error"] != true).then_some(self.value)
    }

    fn error(text: &str) -> Self {
        Self::plain(json!({"error":true,"text":text}))
    }

    fn plain(value: Value) -> Self {
        Self {
            value,
            receipt: None,
        }
    }

    fn write_to(self, stdout: &mut impl Write) -> std::io::Result<()> {
        writeln!(stdout, "{}", self.value)?;
        stdout.flush()?;
        if let Some(mut stream) = self.receipt {
            // Output is final. A lost commit confirmation must never replay it.
            let _ = confirm(stream.as_mut());
        }
        Ok(())
    }
}

fn confirm(stream: &mut dyn Channel) -> std::io::Result<()> {
    if stream.closed() {
        return Ok(());
    }
    let timeout = Some(Duration::from_secs(2));
    stream.read_timeout(timeout)?;
    stream.write_timeout(timeout)?;
    stream.write_all(b"1")?;
    stream.flush()?;
    let mut committed = [0];
    stream.read_exact(&mut committed)?;
    if committed != *b"1" {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

impl Server<'_> {
    fn endpoints(&self) -> Vec<ControlDescriptor> {
        if self.kind.is_none() {
            return descriptor(&self.dir.join("mcp.json")).into_iter().collect();
        }
        running(&self.dir)
    }

    fn catalog(&self) -> Option<Value> {
        let timeout = Duration::from_secs(3);
        if self.kind.is_none() && env::var_os("TERAX_WORKER_FILE").is_some() {
            return self
                .bridge(&json!({"name":"worker_models"}))
                .and_then(Reply::into_catalog);
        }
        if self.kind.is_none() && env::var_os("TERAX_PANE_ID").is_some() {
            return self
                .bridge(&json!({"name":"pane_models"}))
                .and_then(Reply::into_catalog);
        }
        self.endpoints().into_iter().find_map(|e| {
            request(e, json!({"tool":"models"}), timeout).and_then(Reply::into_catalog)
        })
    }

    fn daemon(&self, body: Value) -> Option<Reply> {
        let mut endpoints = self.endpoints();
        if endpoints.len() > 1 {
            endpoints.retain(|e| {
                request(
                    e.clone(),
                    json!({"tool":"locate","meta":body["meta"]}),
                    Duration::from_secs(5),
                )
                .is_some_and(|r| r.value["owned"] == true)
            });
            if endpoints.len() > 1 {
                return Some(Reply::plain(
                    json!({"error":true,"text":"This project is open in multiple Terax instances. Keep it open in only one and try again."}),
                ));
            }
        }
        let Some(e) = endpoints.pop() else {
            return Some(Reply::error("No matching Terax connection for this thread. Ask the person to open its local project in the configured Terax app and check Settings → Agents."));
        };
        request(e, body, Duration::from_secs(57))
    }
}

fn request(endpoint: ControlDescriptor, body: Value, timeout: Duration) -> Option<Reply> {
    call(&endpoint.address, endpoint.token, None, body, timeout)
}

fn call(
    address: &str,
    token: String,
    pane_id: Option<u32>,
    body: Value,
    timeout: Duration,
) -> Option<Reply> {
    let r = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: request_id(),
        token,
        method: "agent_mcp".into(),
        caller: CallerContext { pane_id },
        params: body,
    };
    let (response, stream) = send_request(
        address,
        &r,
        Timeouts {
            connect: CONNECT_TIMEOUT,
            io: timeout,
        },
    )
    .ok()?;
    let value = control_value(response)?;
    let receipt =
        (value["receipt"] == true && value["error"] == false && value["text"].is_string())
            .then_some(stream);
    Some(Reply { value, receipt })
}

fn control_value(response: ControlResponse) -> Option<Value> {
    if !response.ok {
        return (response.error?.code == "caller_unknown")
            .then(|| json!({"error":true,"code":"caller_unknown"}));
    }
    if response.error.is_some() {
        return None;
    }
    response.result
}

impl Server<'_> {
    fn bridge(&self, params: &Value) -> Option<Reply> {
        let thread = params["_meta"]["threadId"].is_string();
        if self.kind == Some("codex") && !thread || self.kind == Some("claude") && thread {
            return Some(Reply::error("This call does not match the configured provider. Use the registered terax MCP tool in the active conversation. Do not send manual MCP requests."));
        }
        let mut body = json!({"tool":params["name"],"args":params.get("arguments").cloned().unwrap_or(json!({})),"meta":params["_meta"],"session":env::var("CLAUDE_CODE_SESSION_ID").ok()});
        #[cfg(unix)]
        {
            body["process"] = json!(unsafe { libc::getppid() });
        }
        if self.kind == Some("claude") {
            let mut endpoints = self.endpoints();
            if endpoints.len() > 1 {
                endpoints
                    .retain(|e| env::var("TERAX_CONTROL_ADDR").ok().as_ref() == Some(&e.address));
            }
            if endpoints.len() != 1 {
                return None;
            }
            let mut probe = body.clone();
            probe["background"] = json!(true);
            let result = request(endpoints.remove(0), probe, Duration::from_secs(57))?;
            if result.value["background"] != false {
                return Some(result);
            }
        }
        let (address, token, pane_id) =
            if let Some(path) = env::var_os("TERAX_WORKER_FILE").filter(|_| self.kind.is_none()) {
                let path = PathBuf::from(path);
                let load = |path: &std::path::Path| {
                    serde_json::from_reader::<_, Value>(private_file(path)?).ok()
                };
                let w = load(&path)?;
                let e = load(&path.parent()?.parent()?.join("endpoint.json"))?;
                let endpoint = validate_endpoint(
                    ControlDescriptor {
                        address: e["address"].as_str()?.into(),
                        token: w["token"].as_str()?.into(),
                        pid: e["pid"].as_u64()?.try_into().ok()?,
                        protocol: PROTOCOL_VERSION,
                        app_version: String::new(),
                    },
                    true,
                )
                .ok()?;
                body["worker"] = w["agent"].clone();
                (endpoint.address, endpoint.token, None)
            } else if body["meta"]["threadId"].is_string() {
                return self.daemon(body);
            } else {
                (
                    env::var("TERAX_CONTROL_ADDR").ok()?,
                    env::var("TERAX_CONTROL_TOKEN").ok()?,
                    Some(env::var("TERAX_PANE_ID").ok()?.parse().ok()?),
                )
            };
        let timeout = if matches!(
            params["name"].as_str(),
            Some("pane_models" | "worker_models")
        ) {
            Duration::from_secs(3)
        } else {
            Duration::from_secs(57)
        };
        call(&address, token, pane_id, body, timeout)
    }

    fn tool_reply(&self, params: &Value, reply: Option<Reply>) -> Reply {
        let Some(reply) = reply else {
            return Reply::error(UNCONFIRMED);
        };
        let value = &reply.value;
        let text = value["text"].as_str();
        if value["error"] == true
            && (value["code"] == "caller_unknown"
                || text.is_some_and(|s| {
                    s.starts_with("caller_unknown: Terax cannot verify this call's live pane.")
                }))
        {
            let kind = if self.kind.is_none() && env::var_os("TERAX_WORKER_FILE").is_some() {
                Some("worker")
            } else if params["_meta"]["threadId"].is_string() {
                Some("codex")
            } else {
                self.kind
            };
            return Reply::error(&caller_guidance(
                kind,
                env::var("CLAUDE_JOB_DIR").ok().as_deref(),
                env::var("CLAUDE_CODE_SESSION_ID").ok().as_deref(),
            ));
        }
        if !value["error"].is_boolean() || text.is_none() {
            return Reply::error(UNCONFIRMED);
        }
        reply
    }

    fn reply(&self, v: &Value) -> Option<Reply> {
        let id = v.get("id")?;
        let p = &v["params"];
        let mut receipt = None;
        let result = match v["method"].as_str()? {
            "initialize" => {
                json!({"protocolVersion":p["protocolVersion"],"serverInfo":{"name":"terax","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}},"instructions":INSTRUCTIONS})
            }
            "ping" => json!({}),
            "tools/list" => {
                json!({"tools":self.catalog().map(|catalog|tools(Some(catalog))).unwrap_or_else(||json!([]))})
            }
            "tools/call" => {
                let reply = self.tool_reply(p, self.bridge(p));
                receipt = reply.receipt;
                let r = reply.value;
                json!({"isError":r["error"]==true,"content":[{"type":"text","text":r["text"]}]})
            }
            _ => {
                return Some(Reply::plain(
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method"}}),
                ))
            }
        };
        Some(Reply {
            value: json!({"jsonrpc":"2.0","id":id,"result":result}),
            receipt,
        })
    }
}
pub(super) fn main(kind: Option<&str>) -> ExitCode {
    if !matches!(kind, None | Some("codex" | "claude")) {
        return ExitCode::from(EXIT_USAGE);
    }
    let Ok(mut dir) = env::current_exe() else {
        return ExitCode::from(EXIT_UNAVAILABLE);
    };
    dir.pop();
    let server = Server { kind, dir };
    let mut stdout = std::io::stdout().lock();
    let mut stdin = std::io::stdin().lock();
    loop {
        let mut line = String::new();
        if !matches!(stdin.by_ref().take(1024*1024).read_line(&mut line),Ok(n) if n>0 && n<1024*1024)
        {
            break;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(v) => server.reply(&v),
            Err(_) => Some(Reply::plain(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}}),
            )),
        };
        if let Some(reply) = response {
            if reply.write_to(&mut stdout).is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}

pub(super) fn flag(args: &[OsString]) -> ExitCode {
    let Some(kind) = args.first().and_then(|v| v.to_str()) else {
        return ExitCode::from(EXIT_USAGE);
    };
    let arguments = match (kind, args.len(), args.get(1).and_then(|v| v.to_str())) {
        ("clear", 1, _) => json!({"kind":"clear"}),
        ("ready" | "needs_you", 2, Some(text)) => json!({"kind":kind,"text":text}),
        _ => {
            eprintln!(
                "Usage: terax agent flag <needs_you|ready> <sentence> or terax agent flag clear"
            );
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let server = Server {
        kind: None,
        dir: PathBuf::new(),
    };
    if server
        .bridge(&json!({"name":"agent_flag","arguments":arguments,"_meta":{"cli":true}}))
        .is_some_and(|r| r.value["error"] == false)
    {
        return ExitCode::SUCCESS;
    }
    eprintln!("Flag refused. Use a verified working Terax pane or the agent_flag tool.");
    ExitCode::from(EXIT_UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io, rc::Rc};
    use terax_control_protocol::channel::{Channel, PeerIdentity};

    #[derive(Default)]
    struct Delivery {
        flushed: Cell<bool>,
        acknowledged: Cell<bool>,
        waited: Cell<bool>,
        timeout: Cell<Option<Duration>>,
        disconnected: bool,
    }

    struct TestChannel(Rc<Delivery>);

    impl Write for TestChannel {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            assert!(self.0.flushed.get());
            assert_eq!(bytes, b"1");
            assert!(!self.0.acknowledged.replace(true));
            Ok(1)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for TestChannel {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(self.0.acknowledged.get());
            assert_eq!(self.0.timeout.get(), Some(Duration::from_secs(2)));
            assert_eq!(buf.len(), 1);
            assert!(!self.0.waited.replace(true));
            Err(io::ErrorKind::TimedOut.into())
        }
    }

    impl Channel for TestChannel {
        fn read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
            self.0.timeout.set(timeout);
            Ok(())
        }
        fn write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
            Ok(())
        }
        fn write_shared(&self, _: &[u8]) -> io::Result<()> {
            unreachable!()
        }
        fn closed(&self) -> bool {
            self.0.disconnected
        }
        fn peer_identity(&self, _: &ControlRequest) -> io::Result<Option<PeerIdentity>> {
            unreachable!()
        }
        fn verify(&self, _: &ControlRequest) -> io::Result<Option<PeerIdentity>> {
            unreachable!()
        }
    }

    #[test]
    fn receipt_requires_a_complete_stdout_flush_and_timeout_never_replays_output() {
        struct Output {
            delivery: Rc<Delivery>,
            bytes: Vec<u8>,
            fail_flush: bool,
        }
        impl Write for Output {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.bytes.write(bytes)
            }
            fn flush(&mut self) -> io::Result<()> {
                assert_eq!(self.bytes, b"{}\n");
                if self.fail_flush {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                self.delivery.flushed.set(true);
                Ok(())
            }
        }
        for (fail_flush, disconnected) in [(true, false), (false, true), (false, false)] {
            let delivery = Rc::new(Delivery {
                disconnected,
                ..Delivery::default()
            });
            let mut output = Output {
                delivery: delivery.clone(),
                bytes: Vec::new(),
                fail_flush,
            };
            let reply = Reply {
                value: json!({}),
                receipt: Some(Box::new(TestChannel(delivery.clone()))),
            };
            assert_eq!(reply.write_to(&mut output).is_err(), fail_flush);
            assert_eq!(output.bytes, b"{}\n");
            let delivered = !fail_flush && !disconnected;
            assert_eq!(delivery.acknowledged.get(), delivered);
            assert_eq!(delivery.waited.get(), delivered);
        }
    }

    #[test]
    fn discovery_explains_how_to_delegate_without_claiming_access() {
        let server = Server {
            kind: Some("codex"),
            dir: PathBuf::new(),
        };
        let init = server
            .reply(&json!({"id":1,"method":"initialize"}))
            .unwrap();
        let guidance = init.value["result"]["instructions"].as_str().unwrap();
        assert!(guidance.contains("agent_start"));
        assert!(guidance.contains("agent_list"));
        assert!(guidance.contains("Settings → Agents"));
        let described = |catalog| {
            let tools = tools(catalog);
            tools
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == "agent_start")
                .unwrap()["description"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let description = described(Some(
            json!({"models":"fixture (fast)", "claudeEfforts":"steady"}),
        ));
        assert!(description.contains("fixture (fast)") && description.contains("steady"));
        for catalog in [None, Some(json!({"models":""}))] {
            let description = described(catalog);
            assert!(description.contains("unavailable"));
            assert!(description.contains("Terax"));
        }
    }

    #[test]
    fn provider_mismatch_is_not_a_caller_refusal() {
        for (kind, meta) in [
            ("codex", json!({})),
            ("claude", json!({"threadId":"private"})),
        ] {
            let server = Server {
                kind: Some(kind),
                dir: PathBuf::new(),
            };
            let reply = server
                .reply(&json!({"id":1,"method":"tools/call",
                "params":{"name":"agent_start","_meta":meta}}))
                .unwrap();
            let result = &reply.value["result"];
            assert_eq!(result["isError"], true);
            let text = result["content"][0]["text"].as_str().unwrap();
            assert!(text.contains("registered") && text.contains("MCP"));
            assert!(!text.contains("caller_unknown") && !text.contains("private"));
        }
    }

    #[test]
    fn only_a_verified_refusal_gets_caller_guidance() {
        let server = Server {
            kind: Some("codex"),
            dir: PathBuf::new(),
        };
        let params = json!({"_meta":{"threadId":"private"}});
        let refused =
            control_value(ControlResponse::failure("id", "caller_unknown", "private")).unwrap();
        let legacy = json!({"error":true,"text":"caller_unknown: Terax cannot verify this call's live pane."});
        for value in [refused, legacy] {
            assert!(Reply::plain(value.clone()).into_catalog().is_none());
            let reply = server.tool_reply(&params, Some(Reply::plain(value)));
            let message = reply.value["text"].as_str().unwrap();
            assert!(message.starts_with("caller_unknown:") && message.contains("Codex"));
            assert!(!message.contains("pane") && !message.contains("private"));
        }
        let specific = "The person did not allow this background session. Do not retry.";
        let reply = server.tool_reply(&params, Some(Reply::error(specific)));
        assert_eq!(reply.value["text"], specific);
        let failed = control_value(ControlResponse::failure(
            "id",
            "unsupported_protocol",
            "private",
        ));
        for reply in [failed.map(Reply::plain), Some(Reply::plain(json!({})))] {
            let result = server.tool_reply(&params, reply);
            assert_eq!(result.value["error"], true);
            assert_eq!(result.value["text"], UNCONFIRMED);
        }
        let worker = caller_guidance(Some("worker"), None, None);
        assert!(worker.contains("worker") && !worker.contains("pane"));
    }

    #[test]
    fn result_turn_is_optional_and_positive() {
        let catalog = tools(None);
        let read = catalog
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "agent_read")
            .unwrap();
        let schema = &read["inputSchema"];
        assert_eq!(schema["required"], json!(["agent"]));
        assert_eq!(schema["properties"]["turn"]["minimum"], 1);
        assert_eq!(schema["properties"]["turn"]["maximum"], u32::MAX);
        assert_eq!(schema["properties"]["turn"]["type"], "integer");
    }

    #[test]
    fn worker_start_schema_does_not_offer_network_access() {
        let catalog = tools(None);
        let start = catalog
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "agent_start")
            .unwrap();
        let schema = &start["inputSchema"];
        assert!(schema["properties"].get("network").is_none());
        assert_eq!(schema["properties"]["read_only"]["type"], "boolean");
        assert_eq!(schema["additionalProperties"], false);
    }

    #[test]
    fn background_failure_resumes_the_same_conversation_without_claiming_attachment() {
        let session = "16916916-9169-4169-8169-169169169169";
        let message = caller_guidance(
            Some("claude"),
            Some("/fixture/jobs/16916916"),
            Some(session),
        );
        assert!(message.contains("could not verify this background process"));
        assert!(message.contains("ask the person to run"));
        assert!(message.contains(&format!(
            "claude stop 16916916 && claude --resume {session}"
        )));
        assert!(!message.contains("fresh session"));
        for (job, id) in [
            ("/fixture/$(bad)", session),
            ("/fixture/16916916", "bad;command"),
            ("/fixture/26916916", session),
        ] {
            let message = caller_guidance(Some("claude"), Some(job), Some(id));
            assert!(!message.contains("bad"));
            assert!(!message.contains('`'));
        }
        assert!(
            !caller_guidance(None, Some("/fixture/16916916"), Some(session))
                .contains("background service")
        );
    }
}
