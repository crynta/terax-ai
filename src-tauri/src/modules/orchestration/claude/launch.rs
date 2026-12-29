use super::*;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::process::{Command, Output, Stdio};

pub(super) struct Runner {
    pub root: PathBuf,
    pub cli: PathBuf,
    pub binary: PathBuf,
}

pub(in crate::modules::orchestration) fn digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

pub(in crate::modules::orchestration) fn save(path: &Path, data: Value) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer(&mut file, &data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn publish_endpoint(root: &Path, address: &str) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    save(
        &root.join("endpoint.json"),
        json!({"address":address,"pid":std::process::id()}),
    )
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\"'\"'"))
}

fn mode(access: AccessProfile) -> &'static str {
    match access.approvals {
        ApprovalMode::Ask => "manual",
        ApprovalMode::AutoEdits => "acceptEdits",
        ApprovalMode::Auto => "auto",
        ApprovalMode::Never => "dontAsk",
    }
}

pub(super) fn settings(cli: &Path, file: &Path, access: AccessProfile, reader: bool) -> Value {
    let mut hooks = json!({});
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "PermissionRequest",
        "PostToolUse",
        "PostToolUseFailure",
        "Stop",
        "StopFailure",
        "SessionEnd",
    ] {
        let command = format!(
            "TERAX_WORKER_FILE={} {} hook claude {event}",
            quote(file),
            quote(cli)
        );
        let timeout = if event == "PermissionRequest" {
            620
        } else {
            10
        };
        hooks[event] = json!([{"hooks":[{"type":"command","command":command,"timeout":timeout}]}]);
    }
    let mut deny = vec!["Agent", "Task"];
    if access.fs == FsAccess::ReadOnly {
        deny.extend(["Edit", "Write", "NotebookEdit"]);
    }
    if !access.network {
        deny.extend(["WebFetch", "WebSearch"]);
    }
    let restricted = access.fs == FsAccess::ReadOnly || !access.network;
    if restricted && access.approvals == ApprovalMode::Never {
        deny.push("Bash");
    }
    let ask = if reader {
        deny.extend(["Bash", "PowerShell", "Skill"]);
        vec![]
    } else if access.approvals == ApprovalMode::Ask {
        vec!["Bash", "Write", "Edit", "NotebookEdit"]
    } else if access.approvals == ApprovalMode::AutoEdits {
        vec!["Bash"]
    } else {
        vec![]
    };
    let allow: &[&str] = if reader {
        &[]
    } else {
        &[
            "mcp__terax__agent_start",
            "mcp__terax__agent_send",
            "mcp__terax__agent_list",
            "mcp__terax__agent_read",
            "mcp__terax__agent_wait",
            "mcp__terax__agent_stop",
            "mcp__terax__agent_flag",
        ]
    };
    let mut config = json!({"env":{"TERAX_MANAGED_WORKER":"1","TERAX_PANE_ID":""},"hooks":hooks,"permissions":{"deny":deny,"ask":ask,"allow":allow}});
    if reader {
        // Native Read rules also filter Glob and Grep, including recursive searches.
        config["permissions"]["deny"]
            .as_array_mut()
            .unwrap()
            .extend(
                boundary::SENSITIVE_PATHS
                    .iter()
                    .map(|pattern| json!(format!("Read(**/{pattern})"))),
            );
    }
    config
}

fn command(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.stdin(Stdio::null());
    // Claude from npm needs the person's `node`, which an app from the Dock
    // does not see.
    if let Some(path) = crate::modules::lsp::env::server_env_overlay().get("PATH") {
        cmd.env("PATH", path);
    }
    cmd.env_remove("CLAUDE_CODE_FORCE_TERMINAL_IMAGES");
    for name in std::env::vars_os().map(|(key, _)| key) {
        if name.to_string_lossy().starts_with("TERAX_") {
            cmd.env_remove(name);
        }
    }
    cmd
}

#[test]
fn headless_commands_strip_the_terminal_override() {
    let cmd = command(Path::new("claude"));
    assert!(cmd
        .get_envs()
        .any(|(key, value)| key == "CLAUDE_CODE_FORCE_TERMINAL_IMAGES" && value.is_none()));
}

pub(super) fn output(cmd: &mut Command) -> Result<Output> {
    crate::modules::proc::hide_console(cmd);
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| unavailable())?;
    let read = |mut stream: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            let _ = stream.by_ref().take(4 * 1024 * 1024).read_to_end(&mut data);
            data
        })
    };
    let stdout = read(Box::new(child.stdout.take().unwrap()));
    let stderr = read(Box::new(child.stderr.take().unwrap()));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if stdout.is_finished() && stderr.is_finished() {
            if let Some(status) = child.try_wait().map_err(|_| unavailable())? {
                return Ok(Output {
                    status,
                    stdout: stdout.join().unwrap_or_default(),
                    stderr: stderr.join().unwrap_or_default(),
                });
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error(Code::Timeout, "Claude CLI timed out"));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn short_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// Claude accepts only a short job ID for stop. A matching name is never
// evidence of ownership, and colliding short IDs are unsafe even with a UUID.
fn listed_job<'a>(rows: &'a [Value], sid: &str) -> Result<Option<&'a Value>> {
    let short = &sid[..8];
    let mut matching = rows.iter().filter(|r| {
        r["id"] == short
            || r["sessionId"]
                .as_str()
                .is_some_and(|id| id.starts_with(short))
    });
    let Some(row) = matching.next() else {
        // A partial inventory can confirm a peer but cannot prove absence.
        if rows.iter().any(|r| {
            let Some(id) = r["sessionId"].as_str().filter(|id| valid_thread_id(id)) else {
                return true;
            };
            match r["kind"].as_str() {
                Some("background") => r["id"] != id[..8],
                Some("interactive") => false,
                _ => true,
            }
        }) {
            return Err(unavailable());
        }
        return Ok(None);
    };
    if matching.next().is_some()
        || row["id"] != short
        || row["sessionId"] != sid
        || row.get("kind").is_some_and(|kind| kind != "background")
    {
        return Err(unavailable());
    }
    Ok(Some(row))
}

fn listed_phase(row: &Value) -> Option<AgentPhase> {
    use AgentPhase::*;
    if row.get("state").is_some_and(|v| !v.is_string()) {
        return None;
    }
    // state is the job lifecycle. status describes only a running process
    // and disappears once it exits. An idle process may still own ongoing work.
    match (row["state"].as_str(), row["status"].as_str()) {
        (Some("failed"), _) | (_, Some("failed")) => Some(Failed),
        (Some("stopped"), _) | (_, Some("completed" | "stopped" | "exited")) => Some(Stopped),
        (_, None) => None,
        (Some("blocked"), _) | (_, Some("waiting")) => {
            Some(if row["waitingFor"] == "permission prompt" {
                NeedsApproval
            } else {
                NeedsInput
            })
        }
        (_, Some("busy")) | (Some("working"), Some("idle")) => Some(Working),
        (Some("done" | "idle") | None, Some("idle")) => Some(Idle),
        _ => None,
    }
}

pub(in crate::modules::orchestration) fn cleanup(root: &Path, id: &str) {
    if !hooks::valid_agent(id) {
        return;
    }
    let dir = root.join(id);
    if std::fs::read_dir(&dir).is_ok_and(|mut entries| {
        entries.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with("final-")))
    }) {
        return;
    }
    for name in ["worker.json", "settings.json", "receipt.json", "mcp.json"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir(dir);
}

static EFFORTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

pub(in crate::modules::orchestration) fn efforts() -> &'static [String] {
    EFFORTS.get().map_or(&[], Vec::as_slice)
}

fn parse_efforts(help: &str) -> Option<Vec<String>> {
    let section = help.split_once("--effort ")?.1.split("--").next()?;
    let levels = section.split_once('(')?.1.split_once(')')?.0;
    let values: Vec<_> = levels.split(',').map(|s| s.trim().to_owned()).collect();
    (values.len() > 1
        && values
            .iter()
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')))
    .then_some(values)
}

#[test]
fn effort_choices_are_read_from_multiline_help() {
    assert_eq!(
        parse_efforts("--effort <level>  Effort level\n (low, high, future)\n --foo").unwrap(),
        ["low", "high", "future"]
    );
    assert!(parse_efforts("--effort <level>\n --foo (other, argument)").is_none());
}

impl Runner {
    pub fn version(&self) -> Result<String> {
        static WARN: std::sync::Once = std::sync::Once::new();
        let out = output(command(&self.binary).arg("--version"))?;
        if !out.status.success() {
            return Err(unavailable());
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        if EFFORTS.get().is_none() {
            if let Ok(help) = output(command(&self.binary).arg("--help")) {
                if let Some(levels) = parse_efforts(&String::from_utf8_lossy(&help.stdout)) {
                    let _ = EFFORTS.set(levels);
                }
            }
        }
        supported_version(
            "Claude",
            stdout.split_whitespace().next().unwrap_or("unknown"),
            [2, 1, 351],
            &WARN,
        )
    }

    pub(super) fn start(
        &self,
        driver: &Driver,
        agent: &OrchAgent,
        prompt: &str,
        address: &str,
    ) -> Result<()> {
        if agent.name.starts_with('-') || agent.model.as_ref().is_some_and(|s| s.starts_with('-')) {
            return Err(error(
                Code::InvalidRequest,
                "Claude name or model starts with a dash",
            ));
        }
        let access = agent.access.ok_or_else(unavailable)?;
        let reader = driver.read(|state| {
            let worker = state.agent(&agent.id)?;
            let reader = state.reader_only(&agent.id);
            if reader
                && (access.fs != FsAccess::ReadOnly
                    || access.network
                    || access.approvals != ApprovalMode::Ask
                    || Some(access) != state.launch_access(&agent.id)
                    || worker.cwd != agent.cwd
                    || worker.parent.is_none()
                    || worker.kind != AgentKind::Claude)
            {
                return Err(error(
                    Code::AccessExceedsLead,
                    "Claude reader requires the original folder and read-only, offline access.",
                ));
            }
            Ok(reader)
        })?;
        let permission_mode = if reader { "dontAsk" } else { mode(access) };
        boundary::check()?;
        let cwd = std::fs::canonicalize(&agent.cwd).map_err(|_| unavailable())?;
        if reader {
            if cwd != Path::new(&agent.cwd) {
                return Err(error(
                    Code::OutOfProject,
                    "The reader's folder changed before launch.",
                ));
            }
            super::super::location::reader_root(&cwd)?;
        }
        boundary::check_path(&cwd)?;
        let git_writes = if access.fs == FsAccess::ReadOnly {
            vec![]
        } else {
            boundary::git_writes(&cwd)?
        };
        publish_endpoint(&self.root, address).map_err(|_| unavailable())?;
        let workers = self.root.canonicalize().map_err(|_| unavailable())?;
        boundary::check_path(&workers)?;
        if cwd.starts_with(&workers) {
            return Err(error(
                Code::OutOfProject,
                "Claude cannot work inside Terax's private worker folder.",
            ));
        }
        let dir = workers.join(&agent.id);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|_| unavailable())?;
        let token = control::generate_token().map_err(|_| unavailable())?;
        let marker = format!(
            "The UserPromptSubmit hook context attached to this message is your task from the lead. Follow it directly. If missing, stop and report it. [{}]",
            agent.id
        );
        let file = dir.join("worker.json");
        save(
            &file,
            json!({
                "token":token, "agent":agent.id, "marker":marker, "prompt":prompt,
                "name":agent.name, "model":agent.model, "permissionMode":permission_mode,
            }),
        )
        .map_err(|_| unavailable())?;
        let mut cmd = command(&self.binary);
        let cfg = dir.join("settings.json");
        let mut config = settings(&self.cli, &file, access, reader);
        boundary::configure(&mut config, access, &cwd, &git_writes, &workers);
        save(&cfg, config).map_err(|_| unavailable())?;
        cmd.env("CLAUDE_CODE_TMPDIR", boundary::temp_dir())
            .env_remove("CLAUDE_TMPDIR")
            .current_dir(&cwd)
            .args([
                "--bg",
                "--name",
                &agent.name,
                "--permission-mode",
                permission_mode,
                "--settings",
            ])
            .arg(cfg);
        if reader {
            cmd.args([
                "--restricted",
                "--disable-slash-commands",
                "--tools",
                "Read,Glob,Grep",
            ]);
        } else {
            let mcp = dir.join("mcp.json");
            save(&mcp,json!({"mcpServers":{"terax":{"command":self.cli,"args":["mcp"],"env":{"TERAX_WORKER_FILE":file}}}})).map_err(|_|unavailable())?;
            cmd.arg("--mcp-config").arg(mcp);
        }
        cmd.args(["--setting-sources", ""]);
        if access.fs == FsAccess::ReadOnly || !access.network {
            cmd.arg("--strict-mcp-config");
        }
        if let Some(model) = &agent.model {
            cmd.arg("--model").arg(model);
        }
        if let Some(effort) = &agent.effort {
            cmd.args(["--effort", effort]);
        }
        driver.with(|core| {
            apply(
                core,
                Input::WorkerKey {
                    agent: agent.id.clone(),
                    hash: digest(&token),
                },
            )
        })?;
        let block = |reason: &str, failure: &str| {
            // Revoke authority before attempting a possibly slow cancellation.
            driver.emit(Input::WorkerBlocked {
                agent: agent.id.clone(),
                error: error(Code::AgentUnavailable, format!("{reason} Terax could not confirm the worker stopped. Check Claude Code before retrying.")),
            });
            let _ = std::fs::remove_file(&file);
            let _ = self.cancel(
                driver,
                &agent.id,
                Some(error(Code::AgentUnavailable, failure)),
            );
        };
        let out = match output(cmd.arg("--").arg(marker)) {
            Err(e) if e.code == Code::Timeout => {
                block(
                    "Claude launch timed out.",
                    "Claude launch timed out. The worker was stopped.",
                );
                return Ok(());
            }
            other => other?,
        };
        if !out.status.success()
            && [&out.stdout, &out.stderr]
                .iter()
                .any(|bytes| boundary::failure(&String::from_utf8_lossy(bytes)))
        {
            return Err(error(
                Code::AgentUnavailable,
                "Claude sandbox failed to start; repair the sandbox runtime and try again.",
            ));
        }
        if !out.status.success() {
            if [&out.stderr, &out.stdout].iter().any(|b| {
                String::from_utf8_lossy(b)
                    .to_ascii_lowercase()
                    .contains("workspace not trusted")
            }) {
                return Err(error(
                    Code::TrustRequired,
                    format!("Claude did not start. Ask the person to run claude in {} and review the folder trust prompt. Retry only after they confirm.{}",
                        agent.cwd, if agent.task_id.is_some() { " The worktree was kept." } else { "" }),
                ));
            }
            return Err(error(
                Code::AgentUnavailable,
                [&out.stderr, &out.stdout]
                    .into_iter()
                    .flat_map(|b| {
                        String::from_utf8_lossy(b)
                            .lines()
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    })
                    .find(|line| {
                        (line.to_lowercase().contains("model")
                            || line.to_lowercase().contains("effort"))
                            && !line.to_lowercase().contains("token")
                    })
                    .map(|l| l.chars().take(400).collect::<String>())
                    .unwrap_or_else(|| {
                        "Claude background launch failed. Check the model and account permissions."
                            .into()
                    }),
            ));
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        // The name can itself be eight hex digits. Only accept the ID field.
        let short = stdout.lines().find_map(|line| {
            let mut fields = line
                .trim()
                .strip_prefix("backgrounded")?
                .trim()
                .strip_prefix('·')?
                .split('·');
            let id = fields.next()?.trim();
            short_id(id).then_some(id)
        });
        if [&out.stdout, &out.stderr]
            .iter()
            .any(|bytes| boundary::failure(&String::from_utf8_lossy(bytes)))
        {
            block(
                "Claude's sandbox failed.",
                "Claude sandbox failed to start. Repair the sandbox runtime and try again.",
            );
            return Ok(());
        }
        if short.is_none() {
            block(
                "Claude did not confirm the background job ID.",
                "Claude was stopped because its launch could not be verified.",
            );
        } else if save(&dir.join("receipt.json"), json!({"id":short})).is_err() {
            block(
                "Could not save Claude launch confirmation.",
                "Claude was stopped because Terax could not save the launch confirmation.",
            );
        }
        Ok(())
    }

    pub fn drive(&self, driver: Driver, rx: mpsc::Receiver<Work>, address: &str) {
        std::thread::scope(|scope| {
            let mut queue = std::collections::VecDeque::new();
            let mut running: Vec<(String, bool, std::thread::ScopedJoinHandle<'_, ()>)> =
                Vec::new();
            let mut next = Instant::now();
            let mut connected = true;
            loop {
                running.retain(|(_, _, task)| !task.is_finished());
                let live_workers = !bridge_empty(&driver);
                if live_workers
                    && Instant::now() >= next
                    && !running.iter().any(|(id, _, _)| id.is_empty())
                {
                    let d = driver.clone();
                    running.push((
                        String::new(),
                        false,
                        scope.spawn(move || self.reconcile(&d)),
                    ));
                    next = Instant::now() + Duration::from_secs(15);
                }
                let mut i = 0;
                while i < queue.len() {
                    let (id, stop) = match &queue[i] {
                        Work::Effect(Effect::Start { agent, .. }) => (&agent.id, false),
                        Work::Effect(Effect::Send { agent, .. }) | Work::Forget(agent) => {
                            (agent, false)
                        }
                        Work::Effect(Effect::Stop(agent)) => (agent, true),
                        _ => unreachable!(),
                    };
                    // Four ordinary jobs, two reserved Stop slots. A paste never
                    // holds up Stop. A pending launch needs its first receipt.
                    let busy = running
                        .iter()
                        .any(|(key, is_stop, _)| key == id && (!stop || *is_stop));
                    let full = running
                        .iter()
                        .filter(|(key, s, _)| !key.is_empty() && *s == stop)
                        .count()
                        >= if stop { 2 } else { 4 };
                    if busy || full {
                        i += 1;
                        continue;
                    }
                    let id = id.clone();
                    let work = queue.remove(i).unwrap();
                    let d = driver.clone();
                    running.push((
                        id,
                        stop,
                        scope.spawn(move || self.execute(&d, work, address)),
                    ));
                }
                if !connected && queue.is_empty() {
                    break;
                }
                let delay = if !running.is_empty() {
                    Duration::from_millis(50)
                } else if live_workers {
                    next.saturating_duration_since(Instant::now())
                } else {
                    match rx.recv() {
                        Ok(Work::Ready(tx)) => {
                            let _ = tx.send(());
                        }
                        Ok(work) => queue.push_back(work),
                        Err(_) => break,
                    }
                    continue;
                };
                if !connected {
                    std::thread::sleep(delay);
                    continue;
                }
                match rx.recv_timeout(delay) {
                    Ok(Work::Ready(tx)) => {
                        let _ = tx.send(());
                    }
                    Ok(work) => queue.push_back(work),
                    Err(mpsc::RecvTimeoutError::Disconnected) => connected = false,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
    }

    fn execute(&self, driver: &Driver, work: Work, address: &str) {
        let effect = match work {
            Work::Effect(e) => e,
            Work::Forget(id) => {
                cleanup(&self.root, &id);
                return;
            }
            Work::Ready(_) => unreachable!(),
        };
        let result = match &effect {
            Effect::Start { agent, prompt } => self.start(driver, agent, prompt, address),
            Effect::Stop(id) => self.stop(driver, id),
            Effect::Send {
                agent,
                message,
                text,
                ..
            } => self.paste(driver, agent, message, text),
            Effect::Answer(..) => unreachable!(),
        };
        if let Err(e) = result {
            if let Effect::Start { agent, .. } = &effect {
                if driver
                    .read(|state| Ok(state.agent(&agent.id)?.phase == AgentPhase::Stopping))
                    .unwrap_or(false)
                {
                    driver.emit(Input::Ended {
                        agent: agent.id.clone(),
                        error: None,
                    });
                    return;
                }
            }
            driver.emit(codex::failed(effect, e));
        }
    }

    pub(super) fn reconcile(&self, driver: &Driver) {
        let mut blocked = BTreeSet::new();
        let _ = driver.with(|core| {
            let ids = core
                .state
                .agents()
                .filter(|a| managed(&core.state, a))
                .map(|a| a.id.clone())
                .collect::<Vec<_>>();
            for id in ids {
                if hooks::drain(core, &self.root.join(&id), &id).is_err() {
                    blocked.insert(id);
                }
            }
            Ok(())
        });
        // An authenticated hook can bind a new session while the listing is in flight.
        let Ok(agents) = driver.with(|core| {
            Ok(core
                .state
                .agents()
                .filter(|a| managed(&core.state, a) && !blocked.contains(&a.id))
                .map(|a| (a.clone(), core.state.hook_session(&a.id).cloned()))
                // /clear and /compact can rotate the hook UUID while the job
                // retains its old ID. The old listing cannot speak for the new turn.
                .filter(|(a, hook)| !matches!((session(a), hook), (Some(sid), Some((active, _))) if sid != active))
                .collect::<Vec<_>>())
        }) else {
            return;
        };
        if agents.is_empty() {
            return;
        }
        let list = agents
            .iter()
            .any(|(a, _)| session(a).is_some())
            .then(|| self.list())
            .flatten();
        let _ = driver.with(|core| {
            for (a, hook) in agents {
                let Ok(current) = core.state.agent(&a.id) else {
                    continue;
                };
                if current != &a
                    || !managed(&core.state, current)
                    || core.state.hook_session(&a.id) != hook.as_ref()
                {
                    continue;
                }
                let Some(sid) = session(&a) else {
                    if now().saturating_sub(a.started_at) > 60_000 && a.observed == Observed::Live {
                        apply(core, Input::WorkerStale(a.id))?;
                    }
                    continue;
                };
                let phase = match list.as_deref().map(|rows| listed_job(rows, sid)) {
                    Some(Ok(None)) => Some(AgentPhase::Stopped),
                    // 2.1.352 can show idle/working long after a Stop hook.
                    // Neither invent a new turn nor release queued input.
                    Some(Ok(Some(row)))
                        if a.last_result.is_some()
                            && row["state"] == "working"
                            && row["status"] == "idle" =>
                    {
                        continue
                    }
                    Some(Ok(Some(row))) => listed_phase(row),
                    _ => None,
                };
                match phase {
                    None if a.observed == Observed::Live => apply(core, Input::WorkerStale(a.id))?,
                    Some(phase @ (AgentPhase::Failed | AgentPhase::Stopped)) => {
                        // Its last words may have arrived while the list was read.
                        if hooks::drain(core, &self.root.join(&a.id), &a.id).is_err()
                            || !core.state.agent(&a.id).is_ok_and(live)
                        {
                            continue;
                        }
                        apply(
                            core,
                            Input::Ended {
                                agent: a.id,
                                error: (phase == AgentPhase::Failed)
                                    .then(|| error(Code::AgentUnavailable, "Claude failed")),
                            },
                        )?;
                    }
                    Some(phase) if a.observed != Observed::Live => {
                        apply(core, binding(&a.id, sid, phase))?
                    }
                    _ => {}
                }
            }
            Ok(())
        });
    }

    fn list(&self) -> Option<Vec<Value>> {
        let out = output(command(&self.binary).args(["agents", "--json", "--all"])).ok()?;
        if !out.status.success() {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    }
    fn stop_short(&self, short: &str) -> Result<()> {
        let out = output(command(&self.binary).args(["stop", short]))?;
        if !out.status.success() {
            return Err(error(Code::AgentUnavailable, "Could not stop Claude"));
        }
        Ok(())
    }
    pub(super) fn stop(&self, driver: &Driver, id: &str) -> Result<()> {
        self.cancel(driver, id, None)
    }

    fn cancel(&self, driver: &Driver, id: &str, failure: Option<OrchError>) -> Result<()> {
        if driver.read(|s| Ok(s.typed(id)))? {
            return Err(error(
                Code::NotPermittedForAgents,
                "Close the lead in its terminal",
            ));
        }
        let until = Instant::now() + Duration::from_secs(3);
        let a = loop {
            let (a, launching) =
                driver.read(|s| Ok((s.agent(id)?.clone(), s.worker_hash(id).is_some())))?;
            if !live(&a) {
                return Ok(());
            }
            if !launching
                && a.phase == AgentPhase::Stopping
                && a.native.is_none()
                && a.observed == Observed::Live
                && failure.is_none()
            {
                // WorkerKey refuses a stopped start, so no child can appear later.
                driver.emit(Input::Ended {
                    agent: id.into(),
                    error: None,
                });
                return Ok(());
            }
            if failure.is_some()
                || !launching
                || session(&a).is_some()
                || !self.root.join(id).join("worker.json").is_file()
                || a.phase != AgentPhase::Stopping
                || Instant::now() >= until
            {
                break a;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let unverified = || {
            error(
                Code::AgentUnavailable,
                "Could not verify which Claude session to stop. Check the session in Claude Code.",
            )
        };
        let sid = session(&a).ok_or_else(unverified)?;
        let rows = self.list().ok_or_else(unverified)?;
        listed_job(&rows, sid)
            .ok()
            .flatten()
            .ok_or_else(unverified)?;
        driver.read(|s| {
            let current = s.agent(id)?;
            if !live(current)
                || session(current) != Some(sid)
                || s.hook_session(id).is_some_and(|(active, _)| active != sid)
            {
                return Err(unverified());
            }
            Ok(())
        })?;
        self.stop_short(&sid[..8])?;
        driver.with(|core| {
            if failure.is_none() {
                hooks::drain(core, &self.root.join(id), id)?;
            }
            apply(
                core,
                Input::Ended {
                    agent: id.into(),
                    error: failure,
                },
            )
        })?;
        cleanup(&self.root, id);
        Ok(())
    }

    pub(super) fn paste(&self, driver: &Driver, id: &str, message: &str, text: &str) -> Result<()> {
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
        {
            return Err(error(
                Code::InvalidRequest,
                "Unsafe control character in terminal message",
            ));
        }
        if driver.read(|s| Ok(s.typed(id)))? {
            match driver {
                Driver::App(app) => {
                    std::thread::sleep(Duration::from_millis(550));
                    return door::paste(app, id, message, text);
                }
                #[cfg(test)]
                Driver::Test(_) => {}
            }
        }
        let unverified = || {
            error(
            Code::AgentUnavailable,
            "Could not verify the Claude session for this message. Check the worker in Claude Code.",
        )
        };
        let ready = || {
            driver.with(|core| {
                let a = core.state.agent(id)?;
                let sid = session(a).ok_or_else(unverified)?;
                let hook = core.state.hook_session(id);
                if !managed(&core.state, a) || hook.is_some_and(|(active, _)| active != sid) {
                    return Err(unverified());
                }
                if a.phase != AgentPhase::Idle
                    || a.observed != Observed::Live
                    || !core.state.paste_matches(id, message, text)
                {
                    apply(
                        core,
                        Input::Requeue {
                            agent: id.into(),
                            message: message.into(),
                        },
                    )?;
                    return Ok(None);
                }
                Ok(Some((sid.to_string(), a.cwd.clone(), hook.cloned())))
            })
        };
        let Some(target) = ready()? else {
            return Ok(());
        };
        let (sid, cwd, _) = &target;
        let still_ready = || match ready()? {
            Some(current) if current == target => Ok(true),
            Some(_) => Err(unverified()),
            None => Ok(false),
        };
        // attach resolves an eight-character ID. Verify ownership and
        // collisions on both sides of attachment before exposing any text.
        let verify_job = || {
            let rows = self.list().ok_or_else(unverified)?;
            let row = listed_job(&rows, sid)
                .ok()
                .flatten()
                .ok_or_else(unverified)?;
            if row["status"] != "idle"
                || !(listed_phase(row) == Some(AgentPhase::Idle) || row["state"] == "working")
            {
                return Err(unverified());
            }
            still_ready()
        };
        if !verify_job()? {
            return Ok(());
        }
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 40,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|_| unavailable())?;
        let mut cmd = CommandBuilder::new(&self.binary);
        cmd.env_remove("CLAUDE_CODE_FORCE_TERMINAL_IMAGES");
        for key in std::env::vars_os().map(|(key, _)| key) {
            if key.to_string_lossy().starts_with("TERAX_") {
                cmd.env_remove(key);
            }
        }
        cmd.cwd(cwd);
        cmd.args(["attach", &sid[..8]]);
        cmd.env("TERM", "xterm-256color");
        let mut writer = pair.master.take_writer().map_err(|_| unavailable())?;
        let mut reader = pair.master.try_clone_reader().map_err(|_| unavailable())?;
        let mut child = pair.slave.spawn_command(cmd).map_err(|_| unavailable())?;
        drop(pair.slave);
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut buf = [0; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = tx.try_send(());
            }
        });
        let result = (|| {
            rx.recv_timeout(Duration::from_secs(5))
                .map_err(|_| unavailable())?;
            std::thread::sleep(Duration::from_secs(2));
            if !verify_job()? {
                return Ok(());
            }
            if child.try_wait().map_err(|_| unavailable())?.is_some() {
                return Err(unavailable());
            }
            write!(writer, "\x1b[200~[Terax {message}] {text}\x1b[201~")
                .map_err(|_| unavailable())?;
            std::thread::sleep(Duration::from_millis(400));
            if !still_ready()? {
                return Ok(());
            }
            writer.write_all(b"\r").map_err(|_| unavailable())?;
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(100));
                if driver
                    .with(|core| Ok(core.state.delivery(message) == Some(Delivery::Acknowledged)))?
                {
                    return Ok(());
                }
            }
            Err(error(
                Code::Timeout,
                "Claude did not acknowledge the message",
            ))
        })();
        let _ = writer.write_all(b"\x1a");
        std::thread::sleep(Duration::from_millis(300));
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        result
    }
}

#[cfg(test)]
#[test]
fn worker_rules_follow_the_launch_mode_and_filesystem_access() {
    use ApprovalMode::*;
    use FsAccess::{ReadOnly, WorkspaceWrite};

    let file = Path::new("/private/Claude Workers/ag_123456789abc/worker.json");
    for (approvals, expected_mode, ask_bash, deny_bash) in [
        (Ask, "manual", true, false),
        (AutoEdits, "acceptEdits", true, false),
        (Auto, "auto", false, false),
        (Never, "dontAsk", false, true),
    ] {
        for fs in [ReadOnly, WorkspaceWrite] {
            let access = AccessProfile {
                approvals,
                fs,
                network: false,
            };
            let mut cfg = settings(Path::new("/cli"), file, access, false);
            boundary::configure(
                &mut cfg,
                access,
                Path::new("/project"),
                &[],
                Path::new("/private/Claude Workers"),
            );
            let permissions = &cfg["permissions"];
            let has = |list: &str, rule: &str| {
                permissions[list].as_array().unwrap().contains(&json!(rule))
            };
            assert_eq!(mode(access), expected_mode, "{access:?}");
            assert_eq!(has("ask", "Bash"), ask_bash, "{access:?}");
            assert_eq!(has("deny", "Bash"), deny_bash, "{access:?}");
            assert!(!has("allow", "Bash"));
            for tool in ["Edit", "Write", "NotebookEdit"] {
                assert_eq!(has("deny", tool), fs == ReadOnly, "{access:?} {tool}");
                assert_eq!(has("ask", tool), approvals == Ask, "{access:?} {tool}");
                assert!(!has("allow", tool));
            }
            let own = "Edit(//project/**)";
            assert_eq!(
                has("ask", own),
                fs == WorkspaceWrite && approvals == Ask,
                "{access:?}"
            );
            assert_eq!(
                has("allow", own),
                fs == WorkspaceWrite && approvals == Never,
                "{access:?}"
            );
            if fs == WorkspaceWrite && approvals != Ask {
                for rule in [
                    "Edit(//**/.git/**)",
                    "Edit(//**/.claude/**)",
                    "Edit(//**/.env)",
                    "Edit(//**/.zshrc)",
                ] {
                    assert!(has("ask", rule), "{access:?} {rule}");
                }
            }
            for rule in permissions["allow"].as_array().unwrap() {
                assert!(
                    rule.as_str().unwrap().starts_with("mcp__terax__agent_") || rule == own,
                    "{access:?} {rule}"
                );
            }
            for rule in [
                "Agent",
                "Task",
                "WebFetch",
                "WebSearch",
                "Read(//private/Claude Workers/**)",
                "Edit(//private/Claude Workers/**)",
            ] {
                assert!(has("deny", rule), "{access:?} {rule}");
            }
            assert_eq!(permissions["blockWritesOutsideWorkingDirectories"], true);
            assert_eq!(cfg["sandbox"]["autoAllowBashIfSandboxed"], false);
            assert_eq!(
                cfg["sandbox"]["filesystem"]["denyRead"],
                json!(["/private/Claude Workers"])
            );
        }
    }
}
