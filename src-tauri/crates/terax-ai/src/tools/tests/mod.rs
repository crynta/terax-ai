mod parity;

use super::*;
use std::sync::Mutex as SyncMutex;

#[derive(Default)]
struct Host {
    scope: &'static str,
    files: SyncMutex<HashMap<String, Value>>,
    paths: HashMap<&'static str, &'static str>,
    overrides: SyncMutex<HashMap<&'static str, Result<Value, String>>>,
    seen: SyncMutex<Vec<&'static str>>,
}

impl ToolHost for Host {
    fn scope_id(&self) -> String {
        self.scope.into()
    }

    fn call<'a>(
        &'a self,
        _: &'a ToolContext,
        request: HostRequest,
        _: Cancellation,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let operation = match request {
                HostRequest::Canonicalize { path } => {
                    if let Some(canonical) = self.paths.get(path.as_str()) {
                        return Ok(json!(canonical));
                    }
                    if path == "/project" || self.files.lock().unwrap().contains_key(&path) {
                        return Ok(json!(path));
                    }
                    return Err("AI file not found".into());
                }
                HostRequest::ReadFile { path } => {
                    return self
                        .files
                        .lock()
                        .unwrap()
                        .get(&path)
                        .cloned()
                        .ok_or("AI file not found".into());
                }
                HostRequest::WriteFile {
                    path,
                    content,
                    expected,
                    new_file,
                } => {
                    self.seen.lock().unwrap().push("write");
                    let mut files = self.files.lock().unwrap();
                    if new_file && files.contains_key(&path) {
                        return Err("already exists".into());
                    }
                    if let Some(expected) = expected
                        && files.get(&path).and_then(|file| file["content"].as_str())
                            != Some(&expected)
                    {
                        return Err("file changed since it was read".into());
                    }
                    files.insert(path, text(&content));
                    return Ok(Value::Null);
                }
                HostRequest::ListDirectory { .. } => "read_dir",
                HostRequest::CreateDirectory { .. } => "mkdir",
                HostRequest::Grep { .. } => "grep",
                HostRequest::Glob { .. } => "glob",
                HostRequest::ShellRun { .. } => "run",
                HostRequest::BackgroundSpawn { .. } => "spawn",
                HostRequest::BackgroundLogs { .. } => "logs",
                HostRequest::BackgroundList => "list",
                HostRequest::BackgroundKill { .. } => "kill",
                HostRequest::TerminalOutput => "terminal",
                HostRequest::AgentOutput => "agent",
                HostRequest::Preview { .. } => "preview",
                HostRequest::Subagent { .. } => "subagent",
                HostRequest::Todos { todos } => {
                    self.seen.lock().unwrap().push("todos");
                    self.overrides
                        .lock()
                        .unwrap()
                        .insert("saved", Ok(json!(todos)));
                    return Ok(Value::Null);
                }
                _ => return Err("unhandled test request".into()),
            };
            self.seen.lock().unwrap().push(operation);
            self.overrides
                .lock()
                .unwrap()
                .get(operation)
                .cloned()
                .unwrap_or(Ok(Value::Null))
        })
    }
}

fn text(content: &str) -> Value {
    json!({"kind":"text","content":content,"size":content.len()})
}

fn context() -> ToolContext {
    ToolContext {
        session_id: "session-a".into(),
        cwd: Some("/project".into()),
        workspace_root: Some("/project".into()),
        read_only: false,
        plan_mode: false,
        state: Arc::default(),
    }
}

async fn run(host: &Host, ctx: &ToolContext, tool: &str, input: Value) -> Value {
    let (_token, cancel) = watch::channel(false);
    execute(host, ctx, tool, input, true, cancel).await
}

fn put(host: &Host, content: Value) {
    host.files
        .lock()
        .unwrap()
        .insert("/project/a.txt".into(), content);
}

fn configured(host: &Host, operation: &'static str, value: Value) {
    host.overrides.lock().unwrap().insert(operation, Ok(value));
}

fn error(value: &Value, fragment: &str) {
    assert!(
        value["error"]
            .as_str()
            .is_some_and(|error| error.contains(fragment)),
        "{value}"
    );
}

#[test]
fn path_guards_match_sensitive_files_and_directories() {
    for path in [
        "/project/.env",
        "/project/.env.local",
        "/project/.env.production",
        "/project/.env.",
        "/project/.env ",
        "/project/.env:stream",
        "/project/.env::DATA",
        "/project/id_rsa.bak",
        "/project/id_ed25519-old",
        "/project/credentials",
        "/project/.npmrc",
        "/project/.pypirc",
        "/project/tls.pem",
        "/project/key.KEY",
        "/project/test.pfx:stream",
        "/project/server.p12.",
        "/project/.ssh/key",
        "/project/.aws/config",
        "/project/.kube/config",
        "/project/.git/config",
        "/etc/hosts",
        "/proc/stat",
        "/sys/information",
        "/project/.GiT",
        r"C:\Users\user\.SSH\config",
        r"\\?\C:\Users\user\.SSH\config",
        r"\\server\share\.git\config",
        r"C:\project\.ssh.:meta\config",
        "/project//.ssh//config",
        "/project/.ssh/",
        "",
        "/project/bad\0path",
        "/project/bad\npath",
        "/project/bad\u{1b}path",
    ] {
        assert!(security::check_readable(path).is_err(), "{path:?}");
        assert!(security::check_writable(path).is_err(), "{path:?}");
    }
    for path in [
        "/project/.sshx/config",
        "/project/id_rsafoo",
        "/Users/user/dev/main.rs",
        r"D:\Development\.gitignored\file",
    ] {
        assert!(security::check_readable(path).is_ok(), "{path}");
        assert!(security::check_writable(path).is_ok(), "{path}");
    }
    for path in [
        "/System",
        "/usr/bin/tool",
        "/Library/LaunchAgents/agent.plist",
        r"C:\WINDOWS\data",
        r"D:\Program Files (x86)\app",
        r"\\?\C:\ProgramData\app",
    ] {
        assert!(security::check_writable(path).is_err(), "{path}");
    }
}

#[test]
fn command_guard_handles_controls_destructive_operations_and_normal_commands() {
    for cmd in [
        "",
        "echo \u{202e}x",
        "echo \u{2066}x\u{2069}",
        "echo \u{200e}a",
        "echo first\necho second",
        "echo first\r",
        "rm -rf /",
        "rm -rf /*",
        "rm -rf /*/",
        "rm -rf //",
        "rm -rf /.",
        "rm -rf /..",
        "rm -rf /./*",
        "rm -rf \"/.\"/*",
        "rm -rf \"/\"/*",
        "rm -rf '/..//./'*",
        "rm -rf '/*'",
        "rm -rf \"/\" extra",
        "rm -rf ${HOME}",
        "rm -rf ~/example",
        "rm -rf $HOME|tee file",
        "rm -rf --no-preserve-root folder",
        "dd of=/dev/disk99",
        "mkfs.ext4 fake-device",
        "diskutil eraseDisk placeholder",
    ] {
        assert!(security::check_shell_command(cmd).is_err(), "{cmd:?}");
        if cmd.ends_with("/*") {
            for suffix in [">output", ">>output", "<input"] {
                let redirected = format!("{cmd}{suffix}");
                assert!(security::check_shell_command(&redirected).is_err());
            }
        }
    }
    for cmd in [
        "printf hello",
        "printf hello>output",
        "echo \"rm -rf /* is dangerous\"",
        "rm -rf \"/ tmp\"",
        "cargo test --locked",
        "pnpm check-types",
        "rm -rf /tmp/build-dir",
        "rm -rf /tmp/*",
        "rm -rf /tmp/*/",
        "rm -rf /./tmp/*",
        "rm -rf ./build",
    ] {
        assert!(security::check_shell_command(cmd).is_ok(), "{cmd}");
    }
    let non_ascii_space = "rm -rf /\u{00a0}foo";
    assert_eq!(
        security::check_shell_command(non_ascii_space).is_err(),
        cfg!(windows)
    );
}

#[tokio::test]
async fn canonical_paths_are_rechecked_for_reads_and_missing_write_targets() {
    let host = Host {
        paths: [
            ("/project/link", "/project/.ssh"),
            ("/project/a.txt", "/project/.env"),
        ]
        .into(),
        ..Default::default()
    };
    let ctx = context();
    error(
        &run(&host, &ctx, "read_file", json!({"path":"a.txt"})).await,
        "sensitive-file",
    );
    error(
        &run(
            &host,
            &ctx,
            "write_file",
            json!({"path":"link/nested/file","content":"x"}),
        )
        .await,
        "protected directory",
    );
    assert!(host.seen.lock().unwrap().is_empty());

    let host = Host {
        paths: [("/project/alias", "/project/a.txt")].into(),
        ..Default::default()
    };
    put(&host, text("safely read"));
    assert_eq!(
        run(&host, &ctx, "read_file", json!({"path":"alias"})).await["path"],
        "/project/a.txt"
    );
    assert_eq!(
        run(&host, &ctx, "read_file", json!({"path":"a.txt"})).await["unchanged"],
        true
    );
    assert_eq!(
        run(
            &host,
            &ctx,
            "read_file",
            json!({"path":"a.txt", "offset":0})
        )
        .await["content"],
        "safely read"
    );
}

#[tokio::test]
async fn replacement_guards_and_atomicity() {
    let host = Host::default();
    let ctx = context();
    put(&host, text("one two two"));
    let edit = |old: &str, new: &str| json!({"path":"a.txt","old_string":old,"new_string":new});
    error(
        &run(&host, &ctx, "edit", edit("one", "new")).await,
        "read-before-edit",
    );
    run(&host, &ctx, "read_file", json!({"path":"a.txt"})).await;

    for (old, new, diagnostic) in [
        ("absent", "new", "not found"),
        ("two", "new", "not unique"),
        ("one", "one", "identical"),
        ("", "new", "empty"),
    ] {
        error(&run(&host, &ctx, "edit", edit(old, new)).await, diagnostic);
    }
    put(&host, json!({"kind":"binary","size":20}));
    error(
        &run(&host, &ctx, "edit", edit("one", "new")).await,
        "binary",
    );
    put(&host, json!({"kind":"toolarge","size":1000,"limit":10}));
    error(
        &run(&host, &ctx, "edit", edit("one", "new")).await,
        "too large",
    );
    put(&host, text("one two two"));
    for (old, diagnostic) in [("absent", "not found"), ("two", "not unique")] {
        let edits = json!({"path":"a.txt","edits":[edit("one","new"),edit(old,"again")]});
        error(&run(&host, &ctx, "multi_edit", edits).await, diagnostic);
    }
    assert!(host.seen.lock().unwrap().is_empty());
    assert_eq!(
        run(&host, &ctx, "edit", edit("one", "new")).await["replacements"],
        1
    );
    assert_eq!(
        run(
            &host,
            &ctx,
            "edit",
            json!({"path":"a.txt","old_string":"two","new_string":"z","replace_all":true})
        )
        .await["replacements"],
        2
    );
    let edits = json!({"path":"a.txt","edits":[edit("new","a"),edit("a z","b")]});
    assert_eq!(
        run(&host, &ctx, "multi_edit", edits).await["replacements"],
        2
    );
    assert_eq!(
        host.files.lock().unwrap()["/project/a.txt"]["content"],
        "b z"
    );
}

#[tokio::test]
async fn plan_applies_only_the_approved_snapshot_in_its_original_scope() {
    let host = Host {
        scope: "original",
        ..Default::default()
    };
    let other = Host {
        scope: "other",
        ..Default::default()
    };
    let mut ctx = context();
    ctx.plan_mode = true;
    let input = json!({"path":"a.txt","content":"new file contents"});
    assert_eq!(
        run(&host, &ctx, "write_file", input.clone()).await["queued_for_plan_review"],
        true
    );
    let plan = ctx.state.pending_plan().await;
    assert!(plan[0].is_new_file);
    assert!(host.files.lock().unwrap().is_empty());
    let (_token, cancel) = watch::channel(false);
    assert!(
        apply_plan(&other, &ctx, &plan[0].id, true, cancel.clone())
            .await
            .is_err()
    );
    apply_plan(&host, &ctx, &plan[0].id, true, cancel.clone())
        .await
        .unwrap();
    assert_eq!(
        host.files.lock().unwrap()["/project/a.txt"]["content"],
        "new file contents"
    );
    assert!(
        apply_plan(&host, &ctx, &plan[0].id, true, cancel.clone())
            .await
            .is_err()
    );

    run(&host, &ctx, "write_file", input).await;
    let plan = ctx.state.pending_plan().await;
    put(&host, text("changed after review"));
    assert!(
        apply_plan(&host, &ctx, &plan[0].id, true, cancel.clone())
            .await
            .is_err()
    );
    apply_plan(&host, &ctx, &plan[0].id, false, cancel)
        .await
        .unwrap();
    assert!(ctx.state.pending_plan().await.is_empty());
    assert_eq!(
        host.files.lock().unwrap()["/project/a.txt"]["content"],
        "changed after review"
    );
}

#[tokio::test]
async fn search_filters_sensitive_hits_and_preserves_truncation() {
    let host = Host::default();
    let ctx = context();
    let long = "a".repeat(165);
    let hits = json!([{"path":"/project/.env","text":"private"},{"path":".ssh/config","text":"private"},{"path":"src/main.rs","text":long}]);
    configured(
        &host,
        "grep",
        json!({"hits":hits,"truncated":true,"files_scanned":3}),
    );
    configured(&host, "glob", json!({"hits":hits,"truncated":false}));
    for tool in ["grep", "glob"] {
        let result = run(&host, &ctx, tool, json!({"pattern":"match"})).await;
        assert_eq!(result["root"], "/project");
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        if tool == "grep" {
            assert_eq!(
                result["hits"][0]["text"],
                format!("{}…[+5]", "a".repeat(160))
            );
            assert_eq!(result["truncated"], true);
            assert_eq!(result["files_scanned"], 3);
        }
    }
}

#[tokio::test]
async fn shell_rejects_unsafe_or_unapproved_inputs_and_preserves_results() {
    let host = Host::default();
    let mut ctx = context();
    let safe = json!({"command":"printf hello"});
    error(
        &run(&host, &ctx, "bash_run", json!({"command":"rm -rf /"})).await,
        "filesystem root",
    );
    error(
        &run(
            &host,
            &ctx,
            "bash_background",
            json!({"command":"rm -rf /"}),
        )
        .await,
        "filesystem root",
    );
    ctx.session_id.clear();
    error(
        &run(&host, &ctx, "bash_run", safe.clone()).await,
        "no active chat session",
    );
    let ctx = context();
    let (_token, cancel) = watch::channel(false);
    error(
        &execute(&host, &ctx, "bash_run", safe.clone(), false, cancel).await,
        "approval",
    );
    assert!(host.seen.lock().unwrap().is_empty());
    for (name, op, input, output) in [
        (
            "bash_run",
            "run",
            safe.clone(),
            json!({"stdout":"hello","exit_code":0,"command":"printf hello"}),
        ),
        (
            "bash_background",
            "spawn",
            safe,
            json!({"handle":1,"ok":true}),
        ),
        (
            "bash_logs",
            "logs",
            json!({"handle":1}),
            json!({"bytes":"hello","next_offset":5}),
        ),
        (
            "bash_list",
            "list",
            json!({}),
            json!({"processes":[{"handle":1}]}),
        ),
        (
            "bash_kill",
            "kill",
            json!({"handle":1}),
            json!({"handle":1,"ok":true}),
        ),
    ] {
        configured(&host, op, output.clone());
        assert_eq!(run(&host, &ctx, name, input).await, output);
    }
}

#[tokio::test]
async fn terminal_and_preview_protect_private_and_disallowed_context() {
    let host = Host::default();
    let ctx = context();
    let input = json!({"command":"printf hello","explanation":"sample"});
    assert_eq!(
        run(&host, &ctx, "suggest_command", input.clone()).await,
        input
    );
    error(
        &run(
            &host,
            &ctx,
            "suggest_command",
            json!({"command":"rm -rf /"}),
        )
        .await,
        "filesystem root",
    );
    error(
        &run(
            &host,
            &ctx,
            "suggest_command",
            json!({"command":"printf hello\n"}),
        )
        .await,
        "control characters",
    );
    assert_eq!(
        run(&host, &ctx, "get_terminal_output", json!({})).await["note"],
        "no active terminal"
    );
    configured(
        &host,
        "terminal",
        json!({"private":true,"output":"private"}),
    );
    error(
        &run(&host, &ctx, "get_terminal_output", json!({})).await,
        "Privacy mode",
    );
    configured(&host, "terminal", json!({"output":"one\ntwo\nthree"}));
    assert_eq!(
        run(&host, &ctx, "get_terminal_output", json!({"lines":2})).await["output"],
        "two\nthree"
    );
    configured(&host, "terminal", json!({"output":"q".repeat(25_000)}));
    let terminal = run(&host, &ctx, "get_terminal_output", json!({})).await;
    assert_eq!(
        terminal["output"].as_str().unwrap(),
        format!("…[truncated]…\n{}", "q".repeat(24_000))
    );
    for url in [
        "http://localhost:3000",
        "http://127.0.0.1:3000",
        "http://[::1]:3000",
        "https://0.0.0.0:3000",
        "https://dev.localhost",
    ] {
        configured(&host, "preview", json!({"ok":true,"url":url}));
        assert_eq!(
            run(&host, &ctx, "open_preview", json!({"url":url})).await["ok"],
            true
        );
    }
    for url in [
        "https://example.com",
        "http://ipc.localhost",
        "file:///home/file",
    ] {
        assert!(run(&host, &ctx, "open_preview", json!({"url":url})).await["error"].is_string());
    }
    configured(
        &host,
        "preview",
        json!({"error":"preview surface unavailable"}),
    );
    error(
        &run(
            &host,
            &ctx,
            "open_preview",
            json!({"url":"http://localhost"}),
        )
        .await,
        "surface unavailable",
    );
}

#[tokio::test]
async fn todos_validate_replacement_and_subagents_cannot_mutate_or_spawn() {
    let host = Host::default();
    let mut ctx = context();
    let input = json!({"todos":[{"title":"Plan","status":"completed","id":"old"},{"title":"Verify","status":"in_progress"}]});
    assert_eq!(
        run(&host, &ctx, "todo_write", input.clone()).await,
        json!({"ok":true,"count":2,"inProgress":"Verify"})
    );
    let storage = host.overrides.lock().unwrap()["saved"]
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(storage[0]["id"], "old");
    assert!(storage[1]["id"].as_str().unwrap().starts_with("t-"));
    let invalid = json!({"todos":[{"title":"A","status":"in_progress"},{"title":"B","status":"in_progress"}]});
    error(
        &run(&host, &ctx, "todo_write", invalid).await,
        "only one todo",
    );
    ctx.session_id.clear();
    error(
        &run(&host, &ctx, "todo_write", input).await,
        "no active session",
    );

    let input = json!({"type":"explore","prompt":"find a test","description":"Tests"});
    let output = json!({"type":"explore","summary":"Found tests","stepCount":2,"durationMs":5});
    configured(&host, "subagent", output.clone());
    assert_eq!(
        run(&host, &ctx, "run_subagent", input.clone()).await,
        output
    );
    host.overrides
        .lock()
        .unwrap()
        .insert("subagent", Err("provider failed".into()));
    let failure = run(&host, &ctx, "run_subagent", input.clone()).await;
    error(&failure, "provider failed");
    assert_eq!(failure["type"], "explore");
    ctx.read_only = true;
    assert_eq!(schemas(&ctx).len(), 4);
    error(&run(&host, &ctx, "run_subagent", input).await, "read-only");
    error(
        &run(
            &host,
            &ctx,
            "write_file",
            json!({"path":"file","content":"x"}),
        )
        .await,
        "read-only",
    );
}

#[tokio::test]
async fn terminal_redaction_and_utf16_caps_apply_before_provider_output() {
    let host = Host::default();
    let ctx = context();
    let buffer = format!("{}\nDB_PASSWORD=synthetic", "界".repeat(25_000));
    configured(&host, "terminal", json!({"output":buffer}));
    configured(
        &host,
        "agent",
        json!({"active":true,"phase":"working","output":buffer}),
    );
    for tool in ["get_terminal_output", "read_agent_output"] {
        let result = run(&host, &ctx, tool, json!({})).await;
        let output = result["output"].as_str().unwrap();
        let retained = output.strip_prefix("…[truncated]…\n").unwrap();
        assert_eq!(retained.encode_utf16().count(), 24_000);
        assert!(retained.ends_with("DB_PASSWORD=<REDACTED>"));
    }
}

#[tokio::test]
async fn plan_mode_does_not_advertise_or_dispatch_immediate_process_mutations() {
    let host = Host::default();
    let mut ctx = context();
    ctx.plan_mode = true;
    let safe = json!({"command":"printf hello"});
    for name in [
        "bash_run",
        "bash_background",
        "bash_kill",
        "spawn_coding_agent",
        "send_to_agent",
    ] {
        assert!(!schemas(&ctx).iter().any(|tool| tool["name"] == name));
        error(&run(&host, &ctx, name, safe.clone()).await, "plan mode");
    }
    assert!(host.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cancelling_a_stalled_read_releases_the_tool_state() {
    struct StalledRead(tokio::sync::Notify);

    impl ToolHost for StalledRead {
        fn scope_id(&self) -> String {
            "fixture".into()
        }

        fn call<'a>(
            &'a self,
            _: &'a ToolContext,
            request: HostRequest,
            _: Cancellation,
        ) -> BoxFuture<'a, Result<Value, String>> {
            Box::pin(async move {
                match request {
                    HostRequest::Canonicalize { path } => Ok(json!(path)),
                    HostRequest::ReadFile { .. } => {
                        self.0.notify_one();
                        std::future::pending().await
                    }
                    _ => Err("unexpected host request".into()),
                }
            })
        }
    }

    let host = StalledRead(tokio::sync::Notify::new());
    let ctx = context();
    let (trigger, token) = watch::channel(false);
    let work = execute(
        &host,
        &ctx,
        "read_file",
        json!({"path":"source.txt"}),
        false,
        token,
    );
    let signal = async {
        host.0.notified().await;
        trigger.send(true).unwrap();
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        tokio::join!(work, signal).0
    })
    .await
    .expect("read must stop waiting for the host at cancellation");
    error(&result, "turn cancelled");
    assert!(ctx.state.inner.try_lock().is_ok());
}

#[tokio::test]
async fn paginated_reads_do_not_seed_default_deduplication_and_same_size_edits_invalidate_it() {
    let host = Host::default();
    let ctx = context();
    let path = json!({"path":"a.txt"});
    put(&host, text("Ab\nsecond"));
    let page = run(
        &host,
        &ctx,
        "read_file",
        json!({"path":"a.txt","offset":1,"limit":1}),
    )
    .await;
    assert_eq!(page["content"], "second");
    assert_eq!(
        run(&host, &ctx, "read_file", path.clone()).await["content"],
        "Ab\nsecond"
    );
    assert_eq!(
        run(&host, &ctx, "read_file", path.clone()).await["unchanged"],
        true
    );
    put(&host, text("BA\nsecond"));
    assert_eq!(
        run(&host, &ctx, "read_file", path).await["content"],
        "BA\nsecond"
    );
}

#[tokio::test]
async fn long_line_continuation_resumes_on_a_utf8_boundary() {
    let host = Host::default();
    let ctx = context();
    let prefix = "界".repeat(25_599);
    put(&host, text(&format!("{prefix}🚀tail\nsecond")));
    let schema = schemas(&ctx)
        .into_iter()
        .find(|tool| tool["name"] == "read_file")
        .unwrap();
    assert!(
        schema["description"]
            .as_str()
            .unwrap()
            .contains("25,600 UTF-16 code units")
    );
    let first = run(&host, &ctx, "read_file", json!({"path":"a.txt"})).await;
    assert_eq!(first["content"], prefix);
    assert_eq!(
        first["next"],
        json!({"offset":0,"byte_offset":prefix.len()})
    );
    let mut next = first["next"].clone();
    next["path"] = json!("a.txt");
    let rest = run(&host, &ctx, "read_file", next).await;
    assert_eq!(rest["content"], "🚀tail\nsecond");
    assert!(rest["next"].is_null());
    let line = run(
        &host,
        &ctx,
        "read_file",
        json!({"path":"a.txt","offset":1,"limit":1}),
    )
    .await;
    assert_eq!(line["content"], "second");
    error(
        &run(
            &host,
            &ctx,
            "read_file",
            json!({"path":"a.txt","byte_offset":1}),
        )
        .await,
        "UTF-8 boundary",
    );
}

#[tokio::test]
async fn file_tools_report_the_utf8_size_of_the_resulting_file() {
    let host = Host::default();
    let ctx = context();
    let input = json!({"path":"a.txt","content":"café\n東京"});
    let write = run(&host, &ctx, "write_file", input).await;
    assert_eq!(write["bytesWritten"], "café\n東京".len());

    run(&host, &ctx, "read_file", json!({"path":"a.txt"})).await;
    let edit = json!({"path":"a.txt","old_string":"東京","new_string":"Zürich"});
    let result = run(&host, &ctx, "edit", edit).await;
    assert_eq!(result["bytesWritten"], "café\nZürich".len());

    let batch = json!({"path":"a.txt","edits":[
        {"old_string":"café","new_string":"thé"},
        {"old_string":"Zürich","new_string":"Montréal"}
    ]});
    let result = run(&host, &ctx, "multi_edit", batch).await;
    assert_eq!(result["bytesWritten"], "thé\nMontréal".len());
    assert_eq!(
        host.files.lock().unwrap()["/project/a.txt"]["content"],
        "thé\nMontréal"
    );
}

#[tokio::test]
async fn directory_tools_list_entries_and_only_create_an_approved_plan() {
    let host = Host::default();
    let mut ctx = context();
    let entries = json!([{"name":"src","kind":"dir"},{"name":"a.txt","kind":"file"}]);
    configured(&host, "read_dir", entries.clone());
    let listing = run(&host, &ctx, "list_directory", json!({"path":"/project"})).await;
    assert_eq!(listing, json!({"path":"/project","entries":entries}));

    ctx.plan_mode = true;
    let input = json!({"path":"src/new"});
    let result = run(&host, &ctx, "create_directory", input).await;
    assert_eq!(result["queued_for_plan_review"], true);
    assert!(result.get("bytesWritten").is_none());
    let plan = ctx.state.pending_plan().await;
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].path, "/project/src/new");
    assert_eq!(host.seen.lock().unwrap().as_slice(), ["read_dir"]);
    let (_token, cancel) = watch::channel(false);
    apply_plan(&host, &ctx, &plan[0].id, true, cancel)
        .await
        .unwrap();
    assert_eq!(host.seen.lock().unwrap().as_slice(), ["read_dir", "mkdir"]);
    assert!(ctx.state.pending_plan().await.is_empty());
}

#[tokio::test]
async fn successful_write_does_not_authorize_edit_and_plan_edits_report_pending() {
    let host = Host::default();
    let mut ctx = context();
    let write = run(
        &host,
        &ctx,
        "write_file",
        json!({"path":"a.txt","content":"one"}),
    )
    .await;
    assert_eq!(write["bytesWritten"], 3);
    let edit = json!({"path":"a.txt","old_string":"one","new_string":"two"});
    error(
        &run(&host, &ctx, "edit", edit.clone()).await,
        "read-before-edit",
    );
    run(&host, &ctx, "read_file", json!({"path":"a.txt"})).await;
    ctx.plan_mode = true;
    let batch = json!({"path":"a.txt","edits":[{"old_string":"one","new_string":"three"}]});
    for (tool, input) in [("edit", edit), ("multi_edit", batch)] {
        let result = run(&host, &ctx, tool, input).await;
        assert_eq!(result["queued_for_plan_review"], true);
        assert_eq!(result["replacements"], 1);
        assert!(result["bytesWritten"].is_null());
    }
    assert_eq!(
        host.files.lock().unwrap().get("/project/a.txt"),
        Some(&text("one"))
    );
}

#[test]
fn quoted_secret_assignments_redact_spaces_and_escapes() {
    let output = redact::sensitive(
        r#"DB_PASSWORD="two \"words\"" CLIENT_SECRET='two \'words\'' PASSWORD=plain keep"#,
    );
    assert_eq!(
        output,
        r#"DB_PASSWORD="<REDACTED>" CLIENT_SECRET='<REDACTED>' PASSWORD=<REDACTED> keep"#
    );
}

#[test]
fn private_key_blocks_preserve_surrounding_context() {
    for label in [
        "PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
        "OPENSSH PRIVATE KEY",
    ] {
        let diff =
            format!("+-----BEGIN {label}-----\r\n+sample\r\n+-----END {label}-----\r\n+keep");
        assert_eq!(redact::sensitive(&diff), "+<REDACTED:private-key>\r\n+keep");
    }
    assert_eq!(
        redact::sensitive("before\n-----BEGIN RSA PRIVATE KEY-----\nsample"),
        "before\n<REDACTED:private-key>"
    );
    assert_eq!(
        redact::sensitive(
            r#"{"key":"-----BEGIN PRIVATE KEY-----\nsample\n-----END PRIVATE KEY-----"}"#
        ),
        r#"{"key":"<REDACTED:private-key>"}"#
    );
}

#[test]
fn private_key_blocks_end_only_at_the_matching_label() {
    let text = concat!(
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\n",
        "Comment: -----END PGP PRIVATE KEY BLOCK-----\n",
        "Comment: x\\n-----END PGP PRIVATE KEY BLOCK-----\n\n",
        "-----END RSA PRIVATE KEY-----\nsample",
    );
    assert_eq!(redact::sensitive(text), "<REDACTED:private-key>");
    let escaped = serde_json::to_string(text).unwrap();
    assert_eq!(redact::sensitive(&escaped), "\"<REDACTED:private-key>");
    let text = format!(
        "{text}\n-----END PGP PRIVATE KEY BLOCK-----\nkeep\n\
         -----BEGIN EC PRIVATE KEY-----\nsample\n-----END EC PRIVATE KEY-----"
    );
    assert_eq!(
        redact::sensitive(&text),
        "<REDACTED:private-key>\nkeep\n<REDACTED:private-key>"
    );
}

#[test]
fn private_key_literals_and_public_blocks_leave_context_intact() {
    for text in [
        "+let header = \"-----BEGIN PRIVATE KEY-----\";\n+keep",
        "PREFIX:\n<<<\n'-----END PRIVATE KEY-----'\n>>>\nSUFFIX:\n<<<\nkeep\n>>>",
        "Look for -----BEGIN PRIVATE KEY----- in the file.\nkeep",
        "build failed\nExpected footer: -----END PRIVATE KEY-----\nready",
        "-----BEGIN CERTIFICATE-----\nsample\n-----END CERTIFICATE-----",
        "-----BEGIN PUBLIC KEY-----\nsample\n-----END PUBLIC KEY-----",
    ] {
        assert_eq!(redact::sensitive(text), text);
    }
}

#[tokio::test]
async fn private_key_tail_is_withheld_by_both_output_tools() {
    let host = Host::default();
    let ctx = context();
    let tail = format!(
        "{}-----END OPENSSH PRIVATE KEY-----\nready",
        "sample\n".repeat(298)
    );
    configured(&host, "terminal", json!({"output":tail}));
    configured(&host, "agent", json!({"active":true,"output":tail}));
    for tool in ["get_terminal_output", "read_agent_output"] {
        let result = run(&host, &ctx, tool, json!({"lines":300})).await;
        assert_eq!(result["output"], "<REDACTED:private-key>\nready");
    }
}
