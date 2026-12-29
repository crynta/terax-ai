//! What ends for good when Terax quits. An agent that can be continued, or
//! that lives in its own service, is not a loss.

use std::collections::HashMap;

use terax_state::agents::reducer::{subagent_counts, Agent, AgentState, WaitingReason};
use terax_state::workspace::close::{Loss, LossKind};

use super::*;
use crate::modules::{agent_state, attention, orchestration};

pub(super) struct Open {
    agent: String,
    title: Option<String>,
    /// None when it only waits for the next prompt.
    busy: Option<LossKind>,
    /// Closing its terminal does not stop it.
    survives: bool,
}

#[derive(Default)]
pub(super) struct Running {
    panes: HashMap<u32, Open>,
    answering: bool,
    unsaved: bool,
}

pub(super) fn busy(agent: &Agent) -> Option<LossKind> {
    match agent.state {
        AgentState::NeedsApproval => Some(LossKind::Waiting),
        AgentState::NeedsInput if agent.waiting_reason != Some(WaitingReason::Idle) => {
            Some(LossKind::Waiting)
        }
        AgentState::Working => Some(LossKind::Working),
        _ if subagent_counts(agent).running > 0 => Some(LossKind::Working),
        _ => None,
    }
}

/// Read before the workspace is locked. Agents may lock it themselves.
pub(super) fn running(app: &AppHandle) -> Running {
    let (agents, answering) = agent_state::open_agents(app);
    let attached = orchestration::attached_panes(app);
    let panes = agents
        .into_iter()
        .map(|(leaf, agent, title)| {
            let survives = attached.contains(&leaf)
                || agent.agent.eq_ignore_ascii_case("claude")
                    && agent
                        .session_id
                        .as_deref()
                        .is_some_and(attention::background_session);
            let open = Open {
                busy: busy(&agent),
                agent: agent.agent.to_ascii_lowercase(),
                title,
                survives,
            };
            (leaf, open)
        })
        .collect();
    Running {
        panes,
        answering,
        unsaved: orchestration::unsaved(app),
    }
}

/// What runs in a terminal beside its shell: whether anything does besides the
/// agent, and the name of the program in front.
pub(crate) struct Shell {
    pub busy: bool,
    pub others: bool,
    pub program: Option<String>,
}

pub(super) fn find(
    model: &Workspace,
    running: &Running,
    confirm_processes: bool,
    mut shell: impl FnMut(u32) -> Shell,
) -> Vec<Loss> {
    let mut losses = Vec::new();
    for tab in model.spaces().iter().flat_map(|space| &space.tabs) {
        let none = Loss {
            kind: LossKind::File,
            name: None,
            agent: None,
            folder: None,
            leaf_id: None,
            tab_id: None,
        };
        match &tab.kind {
            TabKind::Editor {
                path, dirty: true, ..
            } => losses.push(Loss {
                name: folder(path),
                tab_id: Some(tab.id),
                ..none
            }),
            TabKind::Terminal(terminal) => {
                for leaf in terminal.tree.leaf_ids() {
                    let open = running.panes.get(&leaf);
                    let shell = shell(leaf);
                    let known = model.pane_agent(leaf).is_some_and(|a| a.here);
                    let kind = match open {
                        Some(open) if !open.survives && open.busy.is_some() => open.busy,
                        Some(open) if !open.survives && !known && shell.busy => {
                            Some(LossKind::Session)
                        }
                        Some(_) if shell.others => Some(LossKind::Process),
                        None if shell.busy => Some(LossKind::Process),
                        _ => None,
                    };
                    let Some(kind) = kind else { continue };
                    let quiet = matches!(kind, LossKind::Process | LossKind::Session);
                    if quiet && !confirm_processes {
                        continue;
                    }
                    let process = kind == LossKind::Process;
                    losses.push(Loss {
                        kind,
                        name: match open {
                            Some(_) if process => None,
                            Some(open) => open.title.clone(),
                            None => shell.program,
                        },
                        agent: open.filter(|_| !process).map(|open| open.agent.clone()),
                        folder: terminal.tree.leaf_cwd(leaf).and_then(folder),
                        leaf_id: Some(leaf),
                        ..none.clone()
                    });
                }
            }
            _ => {}
        }
    }
    for (kind, is) in [
        (LossKind::Answer, running.answering),
        (LossKind::Unsaved, running.unsaved),
    ] {
        if is {
            losses.push(Loss {
                kind,
                name: None,
                agent: None,
                folder: None,
                leaf_id: None,
                tab_id: None,
            });
        }
    }
    losses
}

fn folder(path: &str) -> Option<String> {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .map(str::to_owned)
}

pub(super) fn of(app: &AppHandle, running: &Running, model: &Workspace) -> Vec<Loss> {
    let ptys = app.state::<PtyState>();
    find(
        model,
        running,
        close_policy(app).confirm_running_terminal,
        |leaf| ptys.pane_shell("main", leaf),
    )
}

/// Everything that quitting now would end, for the updater.
pub(crate) fn on_quit(app: &AppHandle) -> Vec<Loss> {
    let running = running(app);
    app.state::<WorkspaceService>()
        .with_session(|s| Ok(of(app, &running, &s.model)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (Workspace, u32) {
        let mut model = Workspace::new();
        persistence::boot_workspace(
            &mut model,
            BootOptions {
                explicit_launch_dir: Some("/work/app".into()),
                default_env: WorkspaceEnv::Local,
                ..BootOptions::default()
            },
        )
        .unwrap();
        let TabKind::Terminal(t) = &model.spaces()[0].tabs[0].kind else {
            panic!()
        };
        let leaf = t.active_leaf_id;
        (model, leaf)
    }

    fn agent(leaf: u32, busy: Option<LossKind>, survives: bool) -> Running {
        Running {
            panes: [(
                leaf,
                Open {
                    agent: "claude".into(),
                    title: Some("Fix the login".into()),
                    busy,
                    survives,
                },
            )]
            .into(),
            ..Running::default()
        }
    }

    fn kinds(model: &Workspace, running: &Running, confirm: bool, others: bool) -> Vec<LossKind> {
        find(model, running, confirm, |_| Shell {
            busy: true,
            others,
            program: Some("node".into()),
        })
        .iter()
        .map(|l| l.kind)
        .collect()
    }

    #[test]
    fn only_an_agent_at_work_or_out_of_reach_is_a_loss() {
        let (mut model, leaf) = workspace();
        let idle = agent(leaf, None, false);
        assert_eq!(kinds(&model, &idle, true, false), [LossKind::Session]);
        model.agent_running(leaf, Some("claude:01a282fb-034e-7d33-a2e1-2f67e48f5bea"));
        assert!(kinds(&model, &idle, true, false).is_empty());
        // A server left running behind it still counts.
        assert_eq!(kinds(&model, &idle, true, true), [LossKind::Process]);
        for busy in [LossKind::Working, LossKind::Waiting] {
            let working = agent(leaf, Some(busy), false);
            assert_eq!(kinds(&model, &working, true, false), [busy]);
            // "Do not ask about processes" never meant the work of an agent.
            assert_eq!(kinds(&model, &working, false, false), [busy]);
            assert!(kinds(&model, &agent(leaf, Some(busy), true), true, false).is_empty());
        }
    }

    #[test]
    fn processes_are_named_with_their_folder_and_can_be_left_out() {
        let (model, leaf) = workspace();
        let found = |confirm| {
            find(&model, &Running::default(), confirm, |_| Shell {
                busy: true,
                others: false,
                program: Some("node".into()),
            })
        };
        let [loss] = &found(true)[..] else { panic!() };
        assert_eq!(loss.kind, LossKind::Process);
        assert_eq!(loss.name.as_deref(), Some("node"));
        assert_eq!(loss.folder.as_deref(), Some("app"));
        assert_eq!(loss.leaf_id, Some(leaf));
        assert!(found(false).is_empty());
    }

    #[test]
    fn answers_and_results_without_room_count_and_agreement_is_exact() {
        let (model, leaf) = workspace();
        let running = Running {
            answering: true,
            unsaved: true,
            ..agent(leaf, Some(LossKind::Working), false)
        };
        let losses = find(&model, &running, true, |_| Shell {
            busy: true,
            others: false,
            program: None,
        });
        assert_eq!(losses.len(), 3);
        assert!(losses.iter().all(|l| l.agreed(&losses)));
        assert!(!losses[2].agreed(&losses[..2]));
        // The same agent now waits for a decision. That was agreed already.
        let mut asks = losses[0].clone();
        asks.kind = LossKind::Waiting;
        assert!(asks.agreed(&losses[..1]));
    }
}
