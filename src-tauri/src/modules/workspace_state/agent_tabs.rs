use super::*;

impl Session {
    pub(super) fn open_agent(
        &mut self,
        agent: String,
        cwd: String,
    ) -> Result<(TabId, String), String> {
        if let Some(&(tab, leaf)) = self.agent_tabs.get(&agent) {
            if let Some((_, space)) = terminal_leaf(&self.model, tab, leaf) {
                let space = space.id.clone();
                self.model
                    .apply(WorkspaceCommand::FocusTab { tab_id: tab }, now())
                    .map_err(|e| format!("{e:?}"))?;
                self.model
                    .apply_pane(
                        tab,
                        PaneAction::Focus {
                            leaf_id: leaf,
                            request_id: None,
                        },
                    )
                    .map_err(|e| format!("{e:?}"))?;
                return Ok((tab, space));
            }
        }
        let space = self
            .model
            .spaces()
            .iter()
            .find(|s| {
                Some(s.meta.id.as_str()) == self.model.active_id()
                    && s.meta.env == WorkspaceEnv::Local
            })
            .ok_or("Select a local workspace")?
            .meta
            .id
            .clone();
        let id = self
            .model
            .apply(
                WorkspaceCommand::OpenTab {
                    space_id: space.clone(),
                    activate: true,
                    tab: OpenTab::Terminal {
                        cwd: Some(cwd),
                        blocks: false,
                        private: false,
                    },
                },
                now(),
            )
            .map_err(|e| format!("{e:?}"))?
            .ok_or("Could not open terminal")?;
        let leaf = self
            .model
            .space_for_tab(id)
            .and_then(|s| s.tabs.iter().find(|tab| tab.id == id))
            .and_then(|t| match &t.kind {
                TabKind::Terminal(t) => Some(t.active_leaf_id),
                _ => None,
            })
            .ok_or("Missing terminal leaf")?;
        self.agent_tabs.insert(agent, (id, leaf));
        Ok((id, space))
    }
}

pub(crate) fn open_agent_tab(app: &AppHandle, agent: String, cwd: String) -> Result<TabId, String> {
    let service = app.state::<WorkspaceService>();
    service.with_session(|s| {
        let (id, space) = s.open_agent(agent, cwd)?;
        if s.publish(&app.state::<StateStream>(), &[space]) {
            service.changed(s);
        }
        Ok(id)
    })
}

pub(crate) fn terminal_agent(
    app: &AppHandle,
    tab: TabId,
    leaf: u32,
) -> Result<Option<String>, String> {
    app.state::<WorkspaceService>().with_session(|s| {
        let (_, space) = terminal_leaf(&s.model, tab, leaf).ok_or("Terminal closed")?;
        let agent = s
            .agent_tabs
            .iter()
            .find(|(_, pair)| **pair == (tab, leaf))
            .map(|(id, _)| id.clone());
        if agent.is_some() && space.env != WorkspaceEnv::Local {
            return Err("Expected local workspace".into());
        }
        Ok(agent)
    })
}

pub(crate) enum PaneSession {
    /// This exact session is open in the pane.
    Running(String),
    /// The agent ended and its shell goes on.
    Left,
    /// The terminal closed with the agent in it.
    Interrupted,
}

fn space_of(model: &Workspace, leaf: u32) -> Option<String> {
    let space = model.spaces().iter().find(|space| {
        space
            .tabs
            .iter()
            .any(|tab| matches!(&tab.kind, TabKind::Terminal(t) if t.tree.has_leaf(leaf)))
    })?;
    Some(space.meta.id.clone())
}

fn change(app: &AppHandle, leaf: u32, action: impl FnOnce(&mut Workspace) -> bool) {
    let service = app.state::<WorkspaceService>();
    let _ = service.with_session(|s| {
        if action(&mut s.model) {
            if let Some(space) = space_of(&s.model, leaf) {
                s.publish(&app.state::<StateStream>(), &[space]);
                service.changed(s);
            }
        }
        Ok(())
    });
}

pub(crate) fn pane_session(app: &AppHandle, leaf: u32, session: PaneSession) {
    if let PaneSession::Running(key) = &session {
        // Continued here, so another pane must not offer it any more.
        let other = app
            .state::<WorkspaceService>()
            .with_session(|s| Ok(s.model.ended_agent_pane(key)))
            .ok()
            .flatten();
        if let Some((_, other)) = other.filter(|(_, other)| *other != leaf) {
            forget_ended(app, other);
        }
    }
    change(app, leaf, |model| match session {
        PaneSession::Running(key) => model.agent_running(leaf, Some(&key)),
        PaneSession::Left => model.agent_running(leaf, None),
        PaneSession::Interrupted => model.agent_interrupted(leaf),
    });
}

/// The session that ended with this pane's last terminal, and its folder.
pub(crate) fn ended_pane(app: &AppHandle, leaf: u32) -> Option<(String, Option<String>)> {
    app.state::<WorkspaceService>()
        .with_session(|s| {
            let agent = s.model.pane_agent(leaf).filter(|a| !a.here);
            Ok(agent.map(|a| {
                let cwd = local_pane(&s.model, leaf).and_then(|(_, cwd)| cwd);
                (a.key.clone(), cwd.map(str::to_owned))
            }))
        })
        .ok()?
}

pub(crate) fn take_wanted(app: &AppHandle, leaf: u32) {
    change(app, leaf, |model| model.take_wanted(leaf));
}

pub(crate) fn forget_ended(app: &AppHandle, leaf: u32) {
    change(app, leaf, |model| model.forget_pane_agent(leaf));
}

/// Show the pane that still offers this session and let it continue there.
pub(crate) fn want_ended(app: &AppHandle, key: &str) -> Option<TabId> {
    let service = app.state::<WorkspaceService>();
    service
        .with_session(|s| {
            let Some((tab, leaf)) = s.model.want_pane_agent(key) else {
                return Ok(None);
            };
            let space = space_of(&s.model, leaf).ok_or("Terminal closed")?;
            s.model
                .apply(WorkspaceCommand::FocusTab { tab_id: tab }, now())
                .map_err(|e| format!("{e:?}"))?;
            s.model
                .apply_pane(
                    tab,
                    PaneAction::Focus {
                        leaf_id: leaf,
                        request_id: None,
                    },
                )
                .map_err(|e| format!("{e:?}"))?;
            s.publish(&app.state::<StateStream>(), &[space]);
            service.changed(s);
            Ok(Some(tab))
        })
        .ok()?
}
