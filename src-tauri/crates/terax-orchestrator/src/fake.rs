use super::*;

#[derive(Default)]
pub struct Fake {
    scheduled: Vec<(u8, AgentId, Input)>,
}

impl Fake {
    pub fn pending(&self) -> bool {
        !self.scheduled.is_empty()
    }

    pub fn tick(&mut self) -> Vec<Input> {
        let mut due = vec![];
        self.scheduled.retain_mut(|(ticks, _, input)| {
            *ticks -= 1;
            if *ticks == 0 {
                due.push(input.clone());
                false
            } else {
                true
            }
        });
        due
    }

    fn finish(&mut self, id: AgentId, ticks: u8, text: &str) {
        self.scheduled
            .retain(|(_, target, input)| target != &id || !matches!(input, Input::Finished { .. }));
        self.scheduled.push((
            ticks,
            id.clone(),
            Input::Finished {
                agent: id,
                status: TurnStatus::Completed,
                text: text.into(),
                continued: false,
            },
        ));
    }
}

impl Connector for Fake {
    fn statuses(&self) -> Vec<ConnectorStatus> {
        [AgentKind::Claude, AgentKind::Codex]
            .map(|kind| ConnectorStatus {
                kind,
                available: true,
                version: Some("fake".into()),
                reason: None,
            })
            .into()
    }
    fn reconcile(&mut self, _: &str) -> Result<Vec<Session>> {
        Ok(vec![])
    }
    fn execute(&mut self, effect: Effect) -> Vec<Input> {
        match effect {
            Effect::Start { agent, prompt } => {
                let id = agent.id;
                let native = match agent.kind {
                    AgentKind::Claude => NativeRef::Claude {
                        session_id: id.clone(),
                        short_id: None,
                    },
                    _ => NativeRef::Codex {
                        thread_id: id.clone(),
                    },
                };
                let session = Session {
                    endpoint: "fake".into(),
                    native,
                    phase: AgentPhase::Working,
                    access: agent.access,
                };
                self.scheduled.push((
                    1,
                    id.clone(),
                    Input::Connected {
                        agent: id.clone(),
                        session,
                    },
                ));
                match prompt.as_str() {
                    "ask" | "approve" => {
                        let (prompt, choices) = if prompt == "ask" {
                            (
                                PromptKind::Question {
                                    text: "Which tests should run?".into(),
                                    options: vec!["Unit".into(), "All".into()],
                                },
                                vec![PromptChoice::Answer],
                            )
                        } else {
                            (
                                PromptKind::Command {
                                    command: "cargo test".into(),
                                    cwd: agent.cwd,
                                    reason: None,
                                },
                                vec![PromptChoice::Allow, PromptChoice::Deny],
                            )
                        };
                        self.scheduled.push((
                            2,
                            id.clone(),
                            Input::Prompt {
                                key: PromptKey {
                                    endpoint: "fake".into(),
                                    native: id,
                                    request: "1".into(),
                                },
                                prompt,
                                choices,
                            },
                        ));
                    }
                    "fail" => self.scheduled.push((
                        3,
                        id.clone(),
                        Input::Ended {
                            agent: id,
                            error: Some(error(Code::AgentUnavailable, "Simulated worker failure")),
                        },
                    )),
                    "lead" => {}
                    "review" => self.finish(id, 5, "Review complete."),
                    _ => self.finish(id, 3, "All checks passed."),
                }
                vec![]
            }
            Effect::Answer(key, answer) => {
                self.finish(
                    key.native.clone(),
                    3,
                    if matches!(answer, PromptAnswer::Deny { .. }) {
                        "Request declined."
                    } else {
                        "Answer received."
                    },
                );
                vec![Input::Resolved(key)]
            }
            Effect::Send { agent, message, .. } => {
                self.finish(agent.clone(), 3, "Message received.");
                vec![
                    Input::Acknowledged {
                        agent: agent.clone(),
                        message,
                    },
                    Input::Working(agent),
                ]
            }
            Effect::Stop(agent) => {
                self.scheduled.retain(|(_, id, _)| id != &agent);
                vec![Input::Ended { agent, error: None }]
            }
        }
    }
}
