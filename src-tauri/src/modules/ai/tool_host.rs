use crate::modules::{
    fs,
    shell::{self, background::BackgroundProc, session::ShellSession},
    workspace::{authorize_spawn_cwd, WorkspaceEnv, WorkspaceRegistry},
};
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
};
use tauri::{AppHandle, Manager};
use terax_ai::tools::{security, Cancellation, HostRequest, ToolContext, ToolHost};

type ResourceKey = (String, String, String);
type AgentShell = Arc<Mutex<ShellSession>>;
type Jobs = HashMap<u32, Arc<BackgroundProc>>;

#[derive(Default)]
pub(crate) struct NativeToolResources {
    shells: Mutex<HashMap<ResourceKey, AgentShell>>,
    jobs: Mutex<HashMap<ResourceKey, Jobs>>,
    next_job: AtomicU32,
    agents: Mutex<HashMap<ResourceKey, ManagedAgent>>,
}

impl NativeToolResources {
    pub(crate) fn close_session(&self, _app: &AppHandle, session_id: &str) {
        Self::stop_jobs(self.detach(|(id, _, _)| id == session_id));
    }

    pub(crate) fn close_window(&self, owner: &str) {
        let jobs = self.detach(|(_, window, _)| window == owner);
        if !jobs.is_empty() {
            tauri::async_runtime::spawn_blocking(move || Self::stop_jobs(jobs));
        }
    }

    fn detach(&self, remove: impl Fn(&ResourceKey) -> bool) -> Vec<Jobs> {
        self.shells.lock().unwrap().retain(|key, _| !remove(key));
        self.agents.lock().unwrap().retain(|key, _| !remove(key));
        self.jobs
            .lock()
            .unwrap()
            .extract_if(|key, _| remove(key))
            .map(|(_, jobs)| jobs)
            .collect()
    }

    fn stop_jobs(owned: Vec<Jobs>) {
        for jobs in owned {
            for job in jobs.into_values() {
                job.kill();
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ManagedAgent {
    leaf: u32,
    pty: u32,
    rounds: u32,
}

pub(crate) enum LiveRequest {
    TerminalOutput,
    Preview { url: String },
    CreateAgentTab { cwd: Option<String> },
    AgentBuffer { leaf: u32 },
}

pub(crate) trait LiveTools: Send + Sync + 'static {
    /// Enqueue closure of this specific tab on its owning surface.
    fn close_agent_tab(&self, owner: &str, session: &str, tab: u64);

    fn call<'a>(
        &'a self,
        owner: &'a str,
        session: &'a str,
        request: LiveRequest,
        cancel: Cancellation,
    ) -> BoxFuture<'a, Result<Value, String>>;
}

struct ProvisionalTab<'a> {
    live: &'a dyn LiveTools,
    owner: &'a str,
    session: &'a str,
    tab: Option<u64>,
}

impl ProvisionalTab<'_> {
    fn register(
        mut self,
        resources: &NativeToolResources,
        key: ResourceKey,
        agent: ManagedAgent,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        let mut agents = resources.agents.lock().unwrap();
        if *cancel.borrow() {
            return Err("prompt was delivered; the turn stopped before agent registration".into());
        }
        agents.insert(key, agent);
        self.tab = None;
        Ok(())
    }
}

impl Drop for ProvisionalTab<'_> {
    fn drop(&mut self) {
        if let Some(tab) = self.tab {
            self.live.close_agent_tab(self.owner, self.session, tab);
        }
    }
}

pub(crate) struct LiveToolSurface(pub(crate) Arc<dyn LiveTools>);

#[derive(Clone)]
pub(crate) struct NativeToolHost {
    app: AppHandle,
    workspace: WorkspaceEnv,
    owner: String,
    live: Option<Arc<dyn LiveTools>>,
}

impl NativeToolHost {
    pub(crate) fn new(app: AppHandle, workspace: Option<WorkspaceEnv>, owner: String) -> Self {
        let live = app
            .try_state::<LiveToolSurface>()
            .map(|handle| Arc::clone(&handle.0));
        Self {
            app,
            workspace: WorkspaceEnv::from_option(workspace),
            owner,
            live,
        }
    }

    fn key(&self, ctx: &ToolContext) -> ResourceKey {
        (
            ctx.session_id.clone(),
            self.owner.clone(),
            self.workspace_key(),
        )
    }

    async fn live(
        &self,
        ctx: &ToolContext,
        request: LiveRequest,
        cancel: Cancellation,
    ) -> Result<Value, String> {
        if let Some(live) = &self.live {
            return live
                .call(&self.owner, &ctx.session_id, request, cancel)
                .await;
        }
        match request {
            LiveRequest::TerminalOutput => Ok(json!({"output":"","note":"no active terminal"})),
            LiveRequest::AgentBuffer { leaf } => {
                Err(format!("agent terminal {leaf} is unavailable"))
            }
            LiveRequest::Preview { url } => {
                Ok(json!({"error":"preview surface unavailable","url":url}))
            }
            LiveRequest::CreateAgentTab { cwd } => Err(match cwd {
                Some(cwd) => format!("could not spawn the agent in {cwd}"),
                None => "could not spawn the agent".into(),
            }),
        }
    }

    fn workspace_key(&self) -> String {
        match &self.workspace {
            WorkspaceEnv::Local => "local".into(),
            WorkspaceEnv::Wsl { distro } => format!("wsl\x00{distro}"),
        }
    }

    fn agent(&self, ctx: &ToolContext) -> Option<ManagedAgent> {
        let resources = self.app.state::<NativeToolResources>();
        let key = self.key(ctx);
        let agent = *resources.agents.lock().unwrap().get(&key)?;
        if self.pty_id(agent.leaf) != Some(agent.pty) {
            resources.agents.lock().unwrap().remove(&key);
            return None;
        }
        Some(agent)
    }

    fn pty_id(&self, leaf: u32) -> Option<u32> {
        self.app
            .state::<crate::modules::pty::PtyState>()
            .pane_pty(&self.owner, leaf)
    }

    async fn send_pty(
        &self,
        leaf: u32,
        pty: u32,
        bytes: Vec<u8>,
        cancel: Cancellation,
    ) -> Result<(), String> {
        let state = self.app.state::<crate::modules::pty::PtyState>();
        state.write_owned(&self.owner, leaf, pty, bytes, cancel).await
    }

    async fn spawn_agent(
        &self,
        ctx: &ToolContext,
        prompt: String,
        cancel: Cancellation,
    ) -> Result<Value, String> {
        let prompt = prompt.trim();
        if ctx.session_id.is_empty() {
            return Err("no active chat session".into());
        }
        if prompt.is_empty() {
            return Err("empty prompt".into());
        }
        if prompt
            .chars()
            .any(|c| (c < ' ' && !matches!(c, '\r' | '\n' | '\t')) || c == '\u{7f}')
        {
            return Err("prompt contains control characters".into());
        }
        if self.agent(ctx).is_some() {
            return Err("a Claude Code agent is already active in this session; use send_to_agent to give it more work".into());
        }
        let cwd = ctx.cwd.clone().or_else(|| ctx.workspace_root.clone());
        let cwd = if let Some(cwd) = cwd {
            let app = self.app.clone();
            let workspace = self.workspace.clone();
            Some(fs::blocking(move || checked_cwd(&app, &workspace, &cwd)).await?)
        } else {
            None
        };
        let live = self
            .live
            .as_deref()
            .ok_or("managed agent tab surface unavailable")?;
        let created = live
            .call(
                &self.owner,
                &ctx.session_id,
                LiveRequest::CreateAgentTab { cwd },
                cancel.clone(),
            )
            .await?;
        let tab = created["tab_id"]
            .as_u64()
            .ok_or("agent tab missing tab ID")?;
        let provisional = ProvisionalTab {
            live,
            owner: &self.owner,
            session: &ctx.session_id,
            tab: Some(tab),
        };
        let leaf = u32::try_from(
            created["leaf_id"]
                .as_u64()
                .ok_or("agent tab missing leaf ID")?,
        )
        .map_err(|e| e.to_string())?;
        let mut token = cancel.clone();
        let pty = tokio::select! {
            biased;
            _ = token.wait_for(|value| *value) => return Err("turn cancelled".into()),
            result = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                loop {
                    if let Some(pty) = self.pty_id(leaf) { break pty; }
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                }
            }) => result.map_err(|_| "agent terminal did not start")?,
        };
        if *cancel.borrow() {
            return Err("turn cancelled".into());
        }
        if let Err(error) = crate::modules::agent::agent_enable_hooks("claude".into()).await {
            log::debug!("managed agent hooks unavailable: {error}");
        }
        self.send_pty(leaf, pty, b"claude\r".to_vec(), cancel.clone())
            .await?;
        let mut token = cancel.clone();
        tokio::select! {
            biased;
            _ = token.wait_for(|value| *value) => return Err("turn cancelled".into()),
            result = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                loop {
                    if self.pty_id(leaf) != Some(pty) { return Err("agent terminal is no longer available".to_string()); }
                    let snapshot = self.live(ctx, LiveRequest::AgentBuffer { leaf }, cancel.clone()).await?;
                    if snapshot["private"].as_bool() == Some(true) {
                        return Err("agent terminal is in Privacy mode".into());
                    }
                    if snapshot["output"].as_str().is_some_and(|line| line.contains("shortcuts") || line.contains("? for")) {
                        return Ok(());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                }
            }) => result.map_err(|_| "agent prompt did not become ready")??,
        }
        let paste = format!("\x1b[200~{prompt}\x1b[201~");
        self.send_pty(leaf, pty, paste.into_bytes(), cancel.clone())
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        self.send_pty(leaf, pty, vec![b'\r'], cancel.clone())
            .await?;
        let resources = self.app.state::<NativeToolResources>();
        provisional.register(
            &resources,
            self.key(ctx),
            ManagedAgent {
                leaf,
                pty,
                rounds: 0,
            },
            &cancel,
        )?;
        Ok(
            json!({"ok":true,"tab_id":tab,"message":"Claude Code agent spawned. It will start working shortly."}),
        )
    }

    async fn send_agent(
        &self,
        ctx: &ToolContext,
        instruction: String,
        cancel: Cancellation,
    ) -> Result<Value, String> {
        const MAX_ROUNDS: u32 = 3;
        let Some(agent) = self.agent(ctx) else {
            return Err(
                "no Claude Code agent is active in this session; spawn one with spawn_coding_agent"
                    .into(),
            );
        };
        if agent.rounds >= MAX_ROUNDS {
            return Err("agent round limit reached".into());
        }
        let snapshot = self
            .live(
                ctx,
                LiveRequest::AgentBuffer { leaf: agent.leaf },
                cancel.clone(),
            )
            .await?;
        if snapshot["private"].as_bool() == Some(true)
            || snapshot["phase"].as_str() != Some("reviewing")
        {
            return Err("agent terminal is not ready for follow-up instructions".into());
        }
        self.send_pty(
            agent.leaf,
            agent.pty,
            instruction.clone().into_bytes(),
            cancel.clone(),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        self.send_pty(agent.leaf, agent.pty, vec![b'\r'], cancel)
            .await?;
        let resources = self.app.state::<NativeToolResources>();
        let mut agents = resources.agents.lock().unwrap();
        let round = agent.rounds + 1;
        if let Some(active) = agents
            .get_mut(&self.key(ctx))
            .filter(|active| active.pty == agent.pty)
        {
            active.rounds = round;
        }
        Ok(json!({"ok":true,"sent":instruction,"round":round}))
    }

    async fn agent_output(&self, ctx: &ToolContext, cancel: Cancellation) -> Result<Value, String> {
        let Some(agent) = self.agent(ctx) else {
            return Ok(json!({"active":false}));
        };
        let snapshot = self
            .live(ctx, LiveRequest::AgentBuffer { leaf: agent.leaf }, cancel)
            .await?;
        Ok(json!({
            "active":true, "phase":snapshot["phase"], "rounds":agent.rounds, "max_rounds":3,
            "output":snapshot["output"], "private":snapshot["private"]
        }))
    }

    async fn shell(
        &self,
        ctx: &ToolContext,
        request: HostRequest,
        cancel: Cancellation,
    ) -> Result<Value, String> {
        let app = self.app.clone();
        let workspace = self.workspace.clone();
        let cwd = ctx.cwd.clone().or_else(|| ctx.workspace_root.clone());
        let key = self.key(ctx);
        fs::blocking(move || {
            let resources = app.state::<NativeToolResources>();
            if *cancel.borrow() {
                return Err("turn cancelled".into());
            }
            match request {
                HostRequest::ShellRun {
                    command,
                    timeout_secs,
                } => {
                    let existing = resources.shells.lock().unwrap().get(&key).cloned();
                    let shell = if let Some(shell) = existing {
                        shell
                    } else {
                        let start = cwd.ok_or("no active terminal cwd or workspace root")?;
                        let start = checked_cwd(&app, &workspace, &start)?;
                        let new = Arc::new(Mutex::new(ShellSession::new(start, workspace.clone())));
                        let mut shells = resources.shells.lock().unwrap();
                        if *cancel.borrow() {
                            return Err("turn cancelled".into());
                        }
                        Arc::clone(shells.entry(key).or_insert(new))
                    };
                    let shell = shell.lock().unwrap();
                    let canonical = checked_cwd(&app, &workspace, &shell.current_cwd())?;
                    *shell.cwd.lock().unwrap() = canonical;
                    let result = shell.run_cancellable(
                        command.clone(),
                        None,
                        None,
                        shell::clamp_timeout(timeout_secs),
                        Some(&|| *cancel.borrow()),
                    )?;
                    let mut result = serialize(result)?;
                    result["command"] = json!(command);
                    Ok(result)
                }
                HostRequest::BackgroundSpawn {
                    command,
                    cwd: requested,
                } => {
                    let cwd = requested
                        .or(cwd)
                        .ok_or("no active terminal cwd or workspace root")?;
                    let cwd = checked_cwd(&app, &workspace, &cwd)?;
                    if *cancel.borrow() {
                        return Err("turn cancelled".into());
                    }
                    let wsl = workspace.is_wsl();
                    let job =
                        shell::background::spawn(command.clone(), Some(cwd.clone()), workspace)?;
                    let mut jobs = resources.jobs.lock().unwrap();
                    if *cancel.borrow() {
                        drop(jobs);
                        job.kill();
                        if wsl {
                            return Err(
                                "turn cancelled; the WSL workload may still be running".into()
                            );
                        }
                        return Err("turn cancelled".into());
                    }
                    let handle = resources
                        .next_job
                        .fetch_add(1, Ordering::Relaxed)
                        .wrapping_add(1);
                    jobs.entry(key).or_default().insert(handle, job);
                    Ok(json!({"handle":handle,"command":command,"cwd":cwd,"ok":true}))
                }
                HostRequest::BackgroundLogs {
                    handle,
                    since_offset,
                } => {
                    let job = resources
                        .jobs
                        .lock()
                        .unwrap()
                        .get(&key)
                        .and_then(|jobs| jobs.get(&handle))
                        .cloned()
                        .ok_or("no background handle")?;
                    serialize(job.read_logs(since_offset.unwrap_or(0)))
                }
                HostRequest::BackgroundKill { handle } => {
                    let job = resources
                        .jobs
                        .lock()
                        .unwrap()
                        .get(&key)
                        .and_then(|jobs| jobs.get(&handle))
                        .cloned();
                    if let Some(job) = job {
                        job.kill();
                        return background_stop_result(handle, &workspace);
                    }
                    Ok(json!({"handle":handle,"ok":true}))
                }
                HostRequest::BackgroundList => {
                    let all = resources.jobs.lock().unwrap();
                    let mut items: Vec<_> = all
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .map(|(handle, job)| job.info(*handle))
                        .collect();
                    items.sort_unstable_by_key(|job| job.handle);
                    Ok(json!({"processes":items}))
                }
                _ => Err("unsupported shell request".into()),
            }
        })
        .await
    }
}

impl ToolHost for NativeToolHost {
    fn scope_id(&self) -> String {
        format!("{}\x00{}", self.owner, self.workspace_key())
    }

    fn call<'a>(
        &'a self,
        ctx: &'a ToolContext,
        request: HostRequest,
        cancel: Cancellation,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            if *cancel.borrow() {
                return Err("turn cancelled".into());
            }
            let app = self.app.clone();
            let workspace = Some(self.workspace.clone());
            match request {
                HostRequest::Canonicalize { path } => serialize(
                    fs::ai::runtime_canonicalize(app, path, self.workspace.clone()).await?,
                ),
                HostRequest::ReadFile { path } => {
                    serialize(fs::ai::ai_read_file(app, path, workspace).await?)
                }
                HostRequest::WriteFile {
                    path,
                    content,
                    expected,
                    new_file,
                } => {
                    let mutation = fs::ai::RuntimeMutation::File {
                        content,
                        expected,
                        new_file,
                    };
                    fs::ai::runtime_mutate(app, path, self.workspace.clone(), mutation, cancel)
                        .await?;
                    Ok(Value::Null)
                }
                HostRequest::CreateDirectory { path } => {
                    fs::ai::runtime_mutate(
                        app,
                        path,
                        self.workspace.clone(),
                        fs::ai::RuntimeMutation::Directory,
                        cancel,
                    )
                    .await?;
                    Ok(Value::Null)
                }
                HostRequest::ListDirectory { path } => {
                    serialize(fs::ai::ai_read_dir(app, path, workspace).await?)
                }
                HostRequest::Grep {
                    root,
                    pattern,
                    glob,
                    case_insensitive,
                    max_results,
                } => serialize(
                    fs::ai::grep_scoped(
                        app,
                        pattern,
                        root,
                        glob,
                        case_insensitive,
                        Some(max_results),
                        fs::ai::SearchScope {
                            workspace,
                            cancel: Some(cancel),
                        },
                    )
                    .await?,
                ),
                HostRequest::Glob {
                    root,
                    pattern,
                    max_results,
                } => serialize(
                    fs::ai::glob_scoped(
                        app,
                        pattern,
                        root,
                        Some(max_results),
                        fs::ai::SearchScope {
                            workspace,
                            cancel: Some(cancel),
                        },
                    )
                    .await?,
                ),
                request @ (HostRequest::ShellRun { .. }
                | HostRequest::BackgroundSpawn { .. }
                | HostRequest::BackgroundLogs { .. }
                | HostRequest::BackgroundList
                | HostRequest::BackgroundKill { .. }) => self.shell(ctx, request, cancel).await,
                HostRequest::TerminalOutput => {
                    self.live(ctx, LiveRequest::TerminalOutput, cancel).await
                }
                HostRequest::Preview { url } => {
                    self.live(ctx, LiveRequest::Preview { url }, cancel).await
                }
                HostRequest::AgentSpawn { prompt } => self.spawn_agent(ctx, prompt, cancel).await,
                HostRequest::AgentSend { instruction } => {
                    self.send_agent(ctx, instruction, cancel).await
                }
                HostRequest::AgentOutput => self.agent_output(ctx, cancel).await,
                HostRequest::Subagent { .. } => {
                    Err("subagent execution belongs to the runtime".into())
                }
                HostRequest::Todos { todos } => {
                    let id = ctx.session_id.clone();
                    fs::blocking(move || {
                        if *cancel.borrow() {
                            return Err("turn cancelled".into());
                        }
                        super::storage::save_todos(&app, &id, todos)?;
                        Ok(Value::Null)
                    })
                    .await
                }
            }
        })
    }
}

fn background_stop_result(handle: u32, workspace: &WorkspaceEnv) -> Result<Value, String> {
    if workspace.is_wsl() {
        return Err("stop requested; the WSL workload may still be running".into());
    }
    Ok(json!({"handle":handle,"ok":true}))
}

fn serialize(value: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

fn checked_cwd(app: &AppHandle, workspace: &WorkspaceEnv, cwd: &str) -> Result<String, String> {
    security::check_writable(cwd)?;
    let canon = authorize_spawn_cwd(&app.state::<WorkspaceRegistry>(), Some(cwd), workspace)?
        .ok_or("no active terminal cwd or workspace root")?;
    let canonical = fs::to_canon(canon);
    security::check_writable(&canonical)?;
    #[cfg(windows)]
    if let WorkspaceEnv::Wsl { distro } = workspace {
        return fs::file::canonical_wsl_path(&canonical, distro);
    }
    Ok(canonical)
}

#[cfg(test)]
#[path = "tests/tool_host.rs"]
mod tests;
