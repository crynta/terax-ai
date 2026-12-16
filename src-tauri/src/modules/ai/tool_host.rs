use crate::modules::{
    agent_state, fs,
    shell::{self, background::BackgroundProc, session::ShellSession},
    state_stream::{Document, StateStream},
    workspace::{authorize_spawn_cwd, WorkspaceEnv, WorkspaceRegistry},
    workspace_state::assistant,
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
use terax_state::{
    agents::managed::{ManagedPhase, ManagedRegistration},
    workspace::{OpenTab, TabId},
};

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
    pub(crate) fn close_session(&self, app: &AppHandle, session_id: &str) {
        let agents: Vec<_> = self
            .agents
            .lock()
            .unwrap()
            .extract_if(|(id, _, _), _| id == session_id)
            .map(|((_, owner, _), agent)| (owner, agent))
            .collect();
        for (owner, agent) in agents {
            agent_state::update_window(app, &owner, |model| (model.remove_managed(agent.leaf), ()));
        }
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct ManagedAgent {
    tab: TabId,
    leaf: u32,
    pty: u32,
}

struct ProvisionalTab<F: FnOnce()> {
    close: Option<F>,
}

impl<F: FnOnce()> Drop for ProvisionalTab<F> {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            close();
        }
    }
}

#[derive(Clone)]
pub(crate) struct NativeToolHost {
    app: AppHandle,
    workspace: WorkspaceEnv,
    owner: String,
    document: Option<Document>,
    space: Option<String>,
}

impl NativeToolHost {
    pub(crate) fn new(
        app: AppHandle,
        workspace: Option<WorkspaceEnv>,
        owner: String,
        document: Option<Document>,
    ) -> Self {
        let workspace = WorkspaceEnv::from_option(workspace);
        let space = (owner == "main" && document.is_some())
            .then(|| assistant::active_space(&app, &workspace))
            .flatten();
        Self {
            app,
            workspace,
            owner,
            document,
            space,
        }
    }

    fn key(&self, ctx: &ToolContext) -> ResourceKey {
        (
            ctx.session_id.clone(),
            self.owner.clone(),
            self.workspace_key(),
        )
    }

    async fn open_tab(
        &self,
        tab: OpenTab,
        cancel: Cancellation,
    ) -> Result<(TabId, Option<u32>), String> {
        let host = self.clone();
        fs::blocking(move || {
            let (document, space) = host.surface()?;
            if *cancel.borrow() {
                return Err("turn cancelled".into());
            }
            assistant::open_tab(&host.app, document, space, &host.workspace, tab)
        })
        .await
    }

    fn surface(&self) -> Result<(&Document, &str), String> {
        self.document
            .as_ref()
            .zip(self.space.as_deref())
            .ok_or_else(|| "the assistant workspace is unavailable".into())
    }

    async fn terminal_tail(&self, managed: Option<ManagedAgent>) -> Result<Value, String> {
        let host = self.clone();
        fs::blocking(move || {
            let (document, space) = host.surface()?;
            assistant::terminal_tail(
                &host.app,
                document,
                space,
                &host.workspace,
                managed.map(|agent| (agent.tab, agent.leaf, agent.pty)),
            )
        })
        .await
    }

    fn workspace_key(&self) -> String {
        match &self.workspace {
            WorkspaceEnv::Local => "local".into(),
            WorkspaceEnv::Wsl { distro } => format!("wsl\x00{distro}"),
        }
    }

    fn managed_key(&self, ctx: &ToolContext) -> ResourceKey {
        let (id, owner, environment) = self.key(ctx);
        let space = self.space.as_deref().unwrap_or_default();
        (id, owner, format!("{environment}\x00{space}"))
    }

    fn agent(&self, ctx: &ToolContext) -> Option<ManagedAgent> {
        let resources = self.app.state::<NativeToolResources>();
        let key = self.managed_key(ctx);
        let agent = *resources.agents.lock().unwrap().get(&key)?;
        if self.pty_id(agent.leaf) != Some(agent.pty) || self.agent_status(ctx, agent).is_err() {
            let mut agents = resources.agents.lock().unwrap();
            if agents.get(&key) == Some(&agent) {
                agents.remove(&key);
            }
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
        agent: ManagedAgent,
        bytes: Vec<u8>,
        requires_agent: bool,
        cancel: Cancellation,
    ) -> Result<(), String> {
        let (document, space) = self.surface()?;
        self.app
            .state::<StateStream>()
            .with_document(document, || {
                assistant::check_agent_leaf(
                    &self.app,
                    space,
                    &self.workspace,
                    agent.tab,
                    agent.leaf,
                )?;
                let matches = agent_state::update_window(&self.app, &self.owner, |model| {
                    let owns = if requires_agent {
                        model.accepts_claude_prompt(agent.pty, agent.leaf, agent.tab)
                    } else {
                        model.owns_pane(agent.pty, agent.leaf, agent.tab)
                    };
                    (Default::default(), owns)
                });
                matches
                    .then_some(())
                    .ok_or_else(|| "agent terminal is no longer available".to_owned())
            })??;
        let state = self.app.state::<crate::modules::pty::PtyState>();
        state
            .write_owned(&self.owner, agent.leaf, agent.pty, bytes, cancel)
            .await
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
        let task = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut short = task.chars();
        let mut title = format!("claude · {}", short.by_ref().take(32).collect::<String>());
        if short.next().is_some() {
            title.push('…');
        }
        let host = self.clone();
        let create_cancel = cancel.clone();
        let start_cwd = cwd.clone();
        // Return the guard from the blocking worker. If the turn is dropped
        // before it receives the result, dropping that result still closes the tab.
        let (tab, leaf, mut provisional) = fs::blocking(move || {
            let (document, space) = host.surface()?;
            if *create_cancel.borrow() {
                return Err("turn cancelled".into());
            }
            let (tab, leaf) = assistant::open_tab(
                &host.app,
                document,
                space,
                &host.workspace,
                OpenTab::AgentGroup {
                    cwd: start_cwd,
                    title,
                    instances: 1,
                },
            )?;
            let leaf = leaf.ok_or("agent tab missing leaf ID")?;
            let app = host.app;
            Ok((
                tab,
                leaf,
                ProvisionalTab {
                    close: Some(move || {
                        tauri::async_runtime::spawn_blocking(move || {
                            assistant::close_provisional_leaf(&app, tab, leaf);
                        });
                    }),
                },
            ))
        })
        .await?;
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
        let agent = ManagedAgent { tab, leaf, pty };
        let snapshot = self.terminal_tail(Some(agent)).await?;
        if snapshot["private"].as_bool() == Some(true) {
            return Err("agent terminal is in Privacy mode".into());
        }
        if *cancel.borrow() {
            return Err("turn cancelled".into());
        }
        if let Err(error) = crate::modules::agent::agent_enable_hooks("claude".into()).await {
            log::debug!("managed agent hooks unavailable: {error}");
        }
        self.send_pty(agent, b"claude\r".to_vec(), false, cancel.clone())
            .await?;
        let mut token = cancel.clone();
        tokio::select! {
            biased;
            _ = token.wait_for(|value| *value) => return Err("turn cancelled".into()),
            result = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                loop {
                    if self.pty_id(leaf) != Some(pty) { return Err("agent terminal is no longer available".to_string()); }
                    let snapshot = self.terminal_tail(Some(agent)).await?;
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
        self.send_pty(agent, paste.into_bytes(), true, cancel.clone())
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        self.send_pty(agent, vec![b'\r'], true, cancel.clone())
            .await?;
        let (document, _) = self.surface()?;
        self.app
            .state::<StateStream>()
            .with_document(document, || {
                let resources = self.app.state::<NativeToolResources>();
                let mut agents = resources.agents.lock().unwrap();
                if *cancel.borrow() || self.pty_id(leaf) != Some(pty) {
                    return Err(
                        "prompt was delivered; the turn stopped before agent registration"
                            .to_owned(),
                    );
                }
                agent_state::update_window(&self.app, &self.owner, |model| {
                    let update = model.register_running_managed(
                        pty,
                        ManagedRegistration {
                            leaf_id: leaf,
                            tab_id: tab,
                            session_id: ctx.session_id.clone(),
                            task,
                            cwd,
                            max_rounds: None,
                        },
                    );
                    let registered = update.is_some();
                    (update.unwrap_or_default(), registered)
                })
                .then_some(())
                .ok_or("agent terminal disappeared before registration")?;
                agents.insert(self.managed_key(ctx), agent);
                provisional.close = None;
                Ok::<_, String>(())
            })??;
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
        let Some(agent) = self.agent(ctx) else {
            return Err(
                "no Claude Code agent is active in this session; spawn one with spawn_coding_agent"
                    .into(),
            );
        };
        let status = self.agent_status(ctx, agent)?;
        if status.rounds >= status.max_rounds {
            return Err("agent round limit reached".into());
        }
        if status.phase != ManagedPhase::Reviewing {
            return Err("agent terminal is not ready for follow-up instructions".into());
        }
        self.send_pty(
            agent,
            instruction.clone().into_bytes(),
            true,
            cancel.clone(),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        self.agent_status(ctx, agent)?;
        self.send_pty(agent, vec![b'\r'], true, cancel).await?;
        let (document, _) = self.surface()?;
        self.app
            .state::<StateStream>()
            .with_document(document, || {
                agent_state::update_window(&self.app, &self.owner, |model| {
                    let update = if model
                        .managed_status(agent.pty, agent.leaf, &ctx.session_id)
                        .is_some()
                    {
                        model.bump_round(agent.leaf)
                    } else {
                        Default::default()
                    };
                    (update, ())
                });
            })?;
        Ok(json!({"ok":true,"sent":instruction,"round":status.rounds + 1}))
    }

    fn agent_status(
        &self,
        ctx: &ToolContext,
        agent: ManagedAgent,
    ) -> Result<terax_state::agents::managed::ManagedAgent, String> {
        let (document, _) = self.surface()?;
        self.app
            .state::<StateStream>()
            .with_document(document, || {
                agent_state::update_window(&self.app, &self.owner, |model| {
                    (
                        Default::default(),
                        model.managed_status(agent.pty, agent.leaf, &ctx.session_id),
                    )
                })
                .ok_or_else(|| "agent terminal is no longer available".into())
            })?
    }

    async fn agent_output(&self, ctx: &ToolContext) -> Result<Value, String> {
        let Some(agent) = self.agent(ctx) else {
            return Ok(json!({"active":false}));
        };
        let status = self.agent_status(ctx, agent)?;
        let snapshot = self.terminal_tail(Some(agent)).await?;
        Ok(json!({
            "active":true, "phase":status.phase, "rounds":status.rounds, "max_rounds":status.max_rounds,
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
                HostRequest::TerminalOutput => self.terminal_tail(None).await,
                HostRequest::Preview { url } => {
                    match self
                        .open_tab(OpenTab::Preview { url: url.clone() }, cancel)
                        .await
                    {
                        Ok(_) => Ok(json!({"ok":true,"url":url})),
                        Err(error) => Ok(json!({"error":error,"url":url})),
                    }
                }
                HostRequest::AgentSpawn { prompt } => self.spawn_agent(ctx, prompt, cancel).await,
                HostRequest::AgentSend { instruction } => {
                    self.send_agent(ctx, instruction, cancel).await
                }
                HostRequest::AgentOutput => self.agent_output(ctx).await,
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
