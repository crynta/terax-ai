use super::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::modules::state_stream::StateStream;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod identity;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use identity::Identity;
use terax_control_protocol::{channel::Channel, ControlRequest, ControlResponse};

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decision {
    Pending,
    Allowed,
    Denied,
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
struct Consent {
    identity: Identity,
    project: String,
    request: String,
    decision: Decision,
    plan: bool,
    agent: Option<String>,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Consent {
    fn check(&self, identity: &Identity, project: &str) -> Result<()> {
        if &self.identity != identity || self.project != project {
            return Err(unavailable());
        }
        match self.decision {
            Decision::Allowed => Ok(()),
            Decision::Pending => Err(pending()),
            Decision::Denied => Err(refused()),
        }
    }
    fn answer(&mut self, allow: bool) -> std::result::Result<(), String> {
        if self.decision != Decision::Pending {
            return Err("Request already answered".into());
        }
        self.decision = if allow {
            Decision::Allowed
        } else {
            Decision::Denied
        };
        Ok(())
    }
}

#[cfg(unix)]
#[derive(Default)]
pub(super) struct Consents {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    sessions: BTreeMap<String, Consent>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    restrictions: BTreeMap<String, Identity>,
}
#[cfg(unix)]
fn unavailable() -> OrchError {
    error(
        Code::CallerUnknown,
        "Background consent is unavailable on this connection.",
    )
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn pending() -> OrchError {
    error(
        Code::CallerUnknown,
        "The person was asked in Terax. Continue with other work and try again after they answer.",
    )
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn refused() -> OrchError {
    error(Code::CallerUnknown, "The person did not allow this background session to work with other agents. Do not retry during this process.")
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn claude_binary() -> Option<std::path::PathBuf> {
    crate::modules::lsp::env::resolve_binary("claude")?
        .canonicalize()
        .ok()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn verified(r: &ControlRequest, stream: &dyn Channel) -> Result<Option<(Identity, String)>> {
    let home = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::home_dir().map(|p| p.join(".claude")))
        .ok_or_else(unavailable)?;
    let Some(binary) = claude_binary() else {
        return Ok(None);
    };
    verified_in(r, stream, &home, &binary)
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn verified_in(
    r: &ControlRequest,
    stream: &dyn Channel,
    home: &std::path::Path,
    binary: &std::path::Path,
) -> Result<Option<(Identity, String)>> {
    let Some(peer) = stream.verify(r).map_err(|_| unavailable())? else {
        return Ok(None);
    };
    let found = identity::resolve(peer, home, binary)?;
    stream.verify(r).map_err(|_| unavailable())?;
    Ok(found)
}

#[cfg(unix)]
pub(super) fn caller(
    app: &AppHandle,
    r: &ControlRequest,
    stream: &dyn Channel,
) -> Result<Option<OrchAgent>> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        // Managed workers retain their independent, narrower receipt-based admission.
        if !r.params["worker"].is_null() || r.params["meta"]["threadId"].is_string() {
            return Ok(None);
        }
        let Some((id, name)) = verified(r, stream)? else {
            return Ok(None);
        };
        let location = door::open_location(app, &id.cwd)?;
        let _ = mcp::parse(
            r.params["tool"].as_str().ok_or_else(unavailable)?,
            r.params["args"].clone(),
            &id.cwd,
        )?;
        let service = app.state::<Service>();
        let mut book = service.3.lock().map_err(|_| unavailable())?;
        if let Some(old) = book.sessions.get(&id.session) {
            if !old.identity.live() {
                expire_locked(app, &mut book, &id.session);
            }
        }
        if book
            .sessions
            .values()
            .any(|c| c.identity.pid == id.pid && c.identity.start == id.start && c.identity != id)
        {
            return Err(unavailable());
        }
        if !book.sessions.contains_key(&id.session) {
            if book.sessions.len() >= 64 {
                return Err(error(
                    Code::CapReached,
                    "Too many background consent requests",
                ));
            }
            let fd = identity::watch(&id).map_err(|_| unavailable())?;
            let mut random = [0; 16];
            getrandom::fill(&mut random).map_err(|_| unavailable())?;
            let request = random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            app.state::<StateStream>().attention_update(|l| {
                l.background_request(&request, &id.session, &name, &location.project, now())
            });
            let plan = book.restrictions.get(&id.session) == Some(&id);
            book.sessions.insert(
                id.session.clone(),
                Consent {
                    identity: id.clone(),
                    project: location.project.clone(),
                    request,
                    decision: Decision::Pending,
                    plan,
                    agent: None,
                },
            );
            let app = app.clone();
            let session = id.session.clone();
            tauri::async_runtime::spawn(async move {
                // Readability is process exit; registration failure also withdraws authority.
                // SAFETY: AsyncFd owns this fd until it is dropped.
                if let Ok(watch) = unsafe {
                    tokio::io::unix::AsyncFd::register_with_interest(
                        fd,
                        tokio::io::Interest::READABLE,
                    )
                } {
                    let _ = watch.readable().await;
                }
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    let service = app.state::<Service>();
                    if let Ok(mut book) = service.3.lock() {
                        if book
                            .sessions
                            .get(&session)
                            .is_some_and(|c| c.identity == id)
                        {
                            expire_locked(&app, &mut book, &session);
                        }
                    };
                })
                .await;
            });
            return Err(pending());
        }
        let consent = book.sessions.get_mut(&id.session).unwrap();
        consent.check(&id, &location.project)?;
        if !id.live() {
            return Err(unavailable());
        }
        let agent = adopt(app, consent, location)?;
        Ok(Some(agent))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (app, r, stream);
        Ok(None)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn adopt(app: &AppHandle, consent: &mut Consent, location: Location) -> Result<OrchAgent> {
    run(app, |rt| {
        if let Some(agent) = &consent.agent {
            if rt.engine.state.agent(agent)?.phase == AgentPhase::Idle {
                rt.engine.apply(Input::Working(agent.clone()), now())?;
            }
            return rt.engine.state.agent(agent).cloned();
        }
        let OrchResponse::Started { agent } = rt
            .engine
            .apply(
                Input::Adopt {
                    session: Session {
                        endpoint: "claude:consented".into(),
                        native: NativeRef::Claude {
                            session_id: consent.identity.session.clone(),
                            short_id: None,
                        },
                        access: None,
                        phase: AgentPhase::Working,
                    },
                    location,
                    surface: Surface::Headless,
                    mode: LeadMode::claude(consent.plan),
                },
                now(),
            )?
            .receive()?
        else {
            return Err(unavailable());
        };
        if let Some(bridge) = &mut rt.engine.connector.claude {
            bridge.adopt(agent.id.clone());
        }
        consent.agent = Some(agent.id.clone());
        Ok(*agent)
    })
}

// Serialize revocation with every effect-producing request, including flags.
#[cfg(unix)]
pub(super) fn authorized<T>(
    app: &AppHandle,
    agent: &str,
    action: impl FnOnce() -> Result<T>,
) -> Result<T> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let service = app.state::<Service>();
        let book = service.3.lock().map_err(|_| unavailable())?;
        let consent = book
            .sessions
            .values()
            .find(|c| c.agent.as_deref() == Some(agent))
            .ok_or_else(unavailable)?;
        if consent.decision != Decision::Allowed || !consent.identity.live() {
            return Err(unavailable());
        }
        action()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (app, agent, action);
        Err(unavailable())
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn expire_locked(app: &AppHandle, book: &mut Consents, session: &str) {
    book.restrictions.remove(session);
    if let Some(consent) = book.sessions.remove(session) {
        withdraw(app, &consent);
    }
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn withdraw(app: &AppHandle, consent: &Consent) {
    app.state::<StateStream>()
        .attention_update(|l| l.background_remove(&consent.request));
    if let Some(agent) = &consent.agent {
        let _ = run(app, |rt| {
            rt.engine
                .apply(
                    Input::Ended {
                        agent: agent.clone(),
                        error: None,
                    },
                    now(),
                )
                .map(drop)
        });
    }
}

/// The pane that shows the background session this hook comes from. The hook's
/// process proves the session and the client in front of the pane names it. The
/// environment is no evidence: it is that of whoever started the session.
pub(crate) fn attached(
    app: &AppHandle,
    r: &ControlRequest,
    stream: &dyn Channel,
) -> Option<(u32, u32)> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        if r.params["agent"] != "claude" {
            return None;
        }
        let (id, _) = verified(r, stream).ok()??;
        let panes = app.try_state::<crate::modules::pty::PtyState>()?.in_front();
        shown_in(r, &id, &claude_binary()?, panes)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (app, r, stream);
        None
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn shown_in(
    r: &ControlRequest,
    id: &Identity,
    binary: &std::path::Path,
    panes: Vec<(u32, u32, u32)>,
) -> Option<(u32, u32)> {
    (r.params["payload"]["session_id"] == id.session)
        .then(|| identity::showing(id, binary, panes))?
}

/// The same proof without an app, for the test of the whole way.
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
pub(crate) fn attached_in(
    r: &ControlRequest,
    stream: &dyn Channel,
    home: &std::path::Path,
    binary: &std::path::Path,
    panes: Vec<(u32, u32, u32)>,
) -> Option<(u32, u32)> {
    let (id, _) = verified_in(r, stream, home, binary).ok()??;
    shown_in(r, &id, binary, panes)
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
pub(crate) fn program(pid: u32) -> Option<std::path::PathBuf> {
    identity::executable(pid)
}

pub(crate) fn hook(
    app: &AppHandle,
    r: &ControlRequest,
    stream: &dyn Channel,
) -> Option<ControlResponse> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        if r.params["agent"] != "claude" {
            return None;
        }
        let checked = verified(r, stream);
        let id = match checked {
            Ok(Some((id, _))) => id,
            Ok(None) => return None,
            Err(_) => {
                return Some(ControlResponse::failure(
                    r.id.clone(),
                    "caller_unknown",
                    "Unverified background hook",
                ))
            }
        };
        let service = app.state::<Service>();
        if let Ok(mut book) = service.3.lock() {
            let restricted = r.params["agent"] == "claude"
                && r.params["payload"]["session_id"] == id.session
                && matches!(
                    r.params["payload"]["permission_mode"].as_str(),
                    Some("plan" | "readOnly" | "read-only")
                );
            if restricted {
                book.restrictions.retain(|_, identity| identity.live());
                if book.restrictions.len() < 64 {
                    book.restrictions.insert(id.session.clone(), id.clone());
                }
            }
            if let Some(consent) = book
                .sessions
                .get_mut(&id.session)
                .filter(|c| c.identity == id)
            {
                if consent.decision == Decision::Allowed
                    && r.params["payload"]["session_id"] == id.session
                {
                    if let Some(agent) = &consent.agent {
                        let _ = run(app, |rt| {
                            let input = match r.params["event"].as_str() {
                                Some("UserPromptSubmit") => Some(Input::Working(agent.clone())),
                                Some("Stop" | "StopFailure")
                                    if rt.engine.state.agent(agent)?.phase
                                        == AgentPhase::Working =>
                                {
                                    Some(Input::Finished {
                                        agent: agent.clone(),
                                        status: if r.params["event"] == "Stop" {
                                            TurnStatus::Completed
                                        } else {
                                            TurnStatus::Failed
                                        },
                                        text: r.params["payload"]["last_assistant_message"]
                                            .as_str()
                                            .unwrap_or_default()
                                            .into(),
                                        continued: false,
                                    })
                                }
                                _ => None,
                            };
                            if let Some(input) = input {
                                rt.engine.apply(input, now())?;
                            }
                            Ok(())
                        });
                    }
                }
                // A proven hook can only tighten authority. It cannot grant consent or delivery.
                if restricted {
                    consent.plan = true;
                    if let Some(agent) = &consent.agent {
                        let _ = run(app, |rt| {
                            rt.engine
                                .apply(
                                    Input::ClaudeMode {
                                        agent: agent.clone(),
                                        mode: LeadMode::ClaudePlan,
                                    },
                                    now(),
                                )
                                .map(drop)
                        });
                    }
                }
            }
        }
        Some(ControlResponse::success(
            r.id.clone(),
            serde_json::json!(terax_control_protocol::hook::HookResult {
                accepted: true,
                ..Default::default()
            }),
        ))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (app, r, stream);
        None
    }
}

#[tauri::command]
#[specta::specta]
pub async fn background_decide(
    webview: tauri::Webview,
    request: String,
    allow: bool,
) -> std::result::Result<(), String> {
    if webview.label() != "main" {
        return Err("Main window only".into());
    }
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || decide(&app, &request, allow))
        .await
        .map_err(|_| "Consent unavailable")?
}
fn decide(app: &AppHandle, request: &str, allow: bool) -> std::result::Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let service = app.state::<Service>();
        let mut book = service.3.lock().map_err(|_| "Consent unavailable")?;
        let consent = book
            .sessions
            .values_mut()
            .find(|c| c.request == request)
            .ok_or("Request ended")?;
        if consent.decision != Decision::Pending || !consent.identity.live() {
            return Err("Request ended or already answered".into());
        }
        if allow {
            let location =
                door::open_location(app, &consent.identity.cwd).map_err(|e| e.message)?;
            if location.project != consent.project {
                return Err("Project changed".into());
            }
            adopt(app, consent, location).map_err(|e| e.message)?;
        }
        consent.answer(allow)?;
        app.state::<StateStream>()
            .attention_update(|l| l.background_remove(request));
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (app, request, allow);
        Err("Background consent unavailable".into())
    }
}
#[tauri::command]
#[specta::specta]
pub async fn background_revoke(
    webview: tauri::Webview,
    agent: String,
) -> std::result::Result<(), String> {
    if webview.label() != "main" {
        return Err("Main window only".into());
    }
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let service = app.state::<Service>();
            let mut book = service.3.lock().map_err(|_| "Consent unavailable")?;
            let consent = book
                .sessions
                .values_mut()
                .find(|c| c.agent.as_deref() == Some(&agent))
                .ok_or("Consent ended")?;
            consent.decision = Decision::Denied;
            withdraw(&app, consent);
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (app, agent);
            Err("Background consent unavailable".into())
        }
    })
    .await
    .map_err(|_| "Consent unavailable")?
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests;
