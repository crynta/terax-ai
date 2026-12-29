use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use terax_orchestrator::journal::Store;

/// A disk that can run full between two writes.
#[derive(Default, Clone)]
struct Disk {
    bytes: Rc<RefCell<Option<Vec<u8>>>>,
    full: Rc<Cell<bool>>,
}
impl Store for Disk {
    fn load(&self) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.bytes.borrow().clone())
    }
    fn replace(&self, bytes: &[u8]) -> std::io::Result<()> {
        if self.full.get() {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        *self.bytes.borrow_mut() = Some(bytes.into());
        Ok(())
    }
    fn set_aside(&self, _: &str) -> std::io::Result<String> {
        panic!("unexpected")
    }
}

struct Quiet;
impl Connector for Quiet {
    fn statuses(&self) -> Vec<ConnectorStatus> {
        state().connectors
    }
    fn execute(&mut self, _: Effect) -> Vec<Input> {
        vec![]
    }
    fn reconcile(&mut self, _: &str) -> Result<Vec<Session>> {
        Ok(vec![])
    }
}

fn open(disk: &Disk) -> Engine<Disk, Quiet> {
    Engine::open(disk.clone(), Quiet, Limits::default(), 20).unwrap()
}

fn lead(pty: u32, sid: &str) -> Input {
    let Input::Adopt {
        mut session,
        location,
        surface,
        mode,
    } = pane(pty, sid, false)
    else {
        unreachable!()
    };
    session.endpoint = "claude:pane".into();
    Input::Adopt {
        session,
        location,
        surface,
        mode,
    }
}

#[test]
fn a_damaged_or_newer_journal_is_kept_and_terax_starts_with_an_empty_one() {
    for (bytes, newer) in [
        (&b"corrupt"[..], false),
        (&br#"{"version":7,"data":{"later":true}}"#[..], true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal(dir.path().join("orchestration.json"));
        std::fs::write(&journal.0, bytes).unwrap();
        let s = State::load(&journal, 10).unwrap();
        assert_eq!(s.agents().count(), 0);
        let kept = s.set_aside.clone().unwrap();
        assert_eq!(kept.newer, newer);
        assert_eq!(std::fs::read(&kept.path).unwrap(), bytes);
        assert!(kept.path.contains(if newer { "newer" } else { "damaged" }));
        assert!(!journal.0.exists());
        s.save(&journal).unwrap();
        assert!(State::load(&journal, 11).unwrap().set_aside.is_none());
    }
}

#[test]
fn observations_wait_for_a_full_disk_and_arrive_once_in_order() {
    let disk = Disk::default();
    let mut e = open(&disk);
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    e.state = s;
    disk.full.set(true);
    for input in [
        finish(&worker, false),
        Input::Working(worker.clone()),
        Input::Finished {
            agent: worker.clone(),
            status: TurnStatus::Completed,
            text: "second".into(),
            continued: false,
        },
    ] {
        e.observe(input, 30).unwrap();
    }
    assert!(e.unsaved());
    // Nothing is shown that a crash could take back.
    assert_eq!(e.state.agent(&worker).unwrap().last_result, None);
    let refused = e
        .apply(person(OrchRequest::Start(request(None))), 31)
        .err()
        .unwrap();
    assert!(refused.message.contains("disk"), "{}", refused.message);
    e.retry_save();
    assert!(e.unsaved());
    disk.full.set(false);
    e.retry_save();
    assert!(!e.unsaved());
    let result = e.state.agent(&worker).unwrap().last_result.clone().unwrap();
    assert_eq!(
        (result.turn, &*result.preview, result.at),
        (2, "second", 30)
    );
    e.retry_save();
    assert_eq!(e.state.agent(&lead).unwrap().queued_messages, 1);
    let e = open(&disk);
    assert_eq!(e.state.agent(&lead).unwrap().queued_messages, 1);
    assert_eq!(e.state.turn(&worker), Some(2));
}

#[test]
fn a_replayed_final_event_reports_a_full_disk_so_its_file_is_kept() {
    let disk = Disk::default();
    let mut e = open(&disk);
    let mut s = state();
    let worker = start(&mut s, None);
    e.state = s;
    disk.full.set(true);
    let event = |id: &str| Input::WorkerFinal {
        agent: worker.clone(),
        event: id.into(),
        observation: Box::new(finish(&worker, false)),
    };
    assert_eq!(
        e.apply(event("one"), 30).err().unwrap().code,
        Code::Internal
    );
    disk.full.set(false);
    e.apply(event("one"), 31).unwrap();
    e.apply(event("one"), 32).unwrap();
    assert_eq!(e.state.turn(&worker), Some(1));
}

#[test]
fn a_long_result_is_whole_after_a_restart() {
    let disk = Disk::default();
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    let text = "long answer ".repeat(2000);
    step(
        &mut s,
        Input::Finished {
            agent: worker.clone(),
            status: TurnStatus::Completed,
            text: text.clone(),
            continued: false,
        },
    );
    s.save(&disk).unwrap();
    let mut s = State::load(&disk, 20).unwrap();
    let (
        OrchResponse::ReadResult {
            text: read,
            truncated,
            ..
        },
        _,
    ) = step(
        &mut s,
        person(OrchRequest::Read {
            agent: worker,
            turn: None,
            max_bytes: None,
        }),
    )
    else {
        panic!()
    };
    assert_eq!(read, text);
    assert!(!truncated);
}

#[test]
fn whole_results_never_push_the_journal_over_its_limit() {
    let disk = Disk::default();
    let mut s = state();
    s.limits.overall = 200;
    s.limits.per_project = 200;
    s.limits.hourly = 1000;
    let ids: Vec<_> = (0..120)
        .map(|i| {
            let id = start(&mut s, None);
            let input = Input::Finished {
                agent: id.clone(),
                status: TurnStatus::Completed,
                text: format!("{i} ").repeat(8000),
                continued: false,
            };
            s = s.reduce(input, 100 + i).unwrap().state;
            id
        })
        .collect();
    s.save(&disk).unwrap();
    assert!(disk.bytes.borrow().as_ref().unwrap().len() < 3 * 1024 * 1024);
    let s = State::load(&disk, 300).unwrap();
    let whole = |id: &String| {
        let read = person(OrchRequest::Read {
            agent: id.clone(),
            turn: None,
            max_bytes: None,
        });
        matches!(
            s.reduce(read, 301).unwrap().response,
            OrchResponse::ReadResult {
                truncated: false,
                ..
            }
        )
    };
    assert!(whole(&ids[119]) && !whole(&ids[0]));
}

#[test]
fn a_lead_in_a_terminal_ended_with_terax_and_keeps_its_results() {
    let disk = Disk::default();
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, lead(1, "a")) else {
        panic!()
    };
    let worker = start(&mut s, Some(&agent.id));
    step(&mut s, finish(&worker, false));
    s.save(&disk).unwrap();
    let mut s = State::load(&disk, 500).unwrap();
    let back = s.agent(&agent.id).unwrap();
    assert_eq!(back.phase, AgentPhase::Stopped);
    assert_eq!(back.phase_since, 500);
    assert_eq!(back.queued_messages, 1);
    assert!(s.agent(&worker).unwrap().lead_ended);
    // Only the exact session takes its results and workers back.
    step(&mut s, lead(4, "b"));
    assert_eq!(s.agent(&agent.id).unwrap().queued_messages, 1);
    let (OrchResponse::Started { agent: again }, _) = step(&mut s, lead(5, "a")) else {
        panic!()
    };
    assert_eq!(again.id, agent.id);
    assert!(!s.agent(&worker).unwrap().lead_ended);
}

#[test]
fn a_restarted_service_can_ask_again_with_the_same_request_number() {
    let mut s = state();
    let id = start(&mut s, None);
    let key = PromptKey {
        endpoint: "test".into(),
        native: format!("native-{id}"),
        request: "0".into(),
    };
    let ask = || Input::Prompt {
        key: key.clone(),
        prompt: PromptKind::Permissions {
            summary: "write".into(),
        },
        choices: vec![PromptChoice::Deny],
    };
    step(&mut s, ask());
    step(&mut s, Input::Resolved(key.clone()));
    step(&mut s, ask());
    assert_eq!(s.prompts().count(), 0, "a late copy stays answered");
    step(&mut s, Input::Working(id.clone()));
    let other = PromptKey {
        request: "1".into(),
        ..key.clone()
    };
    step(
        &mut s,
        Input::Prompt {
            key: other.clone(),
            prompt: PromptKind::Permissions {
                summary: "write".into(),
            },
            choices: vec![PromptChoice::Deny],
        },
    );
    step(
        &mut s,
        Input::Disconnected {
            endpoint: "test".into(),
            reason: "gone".into(),
        },
    );
    // The connector withdraws what it still held before it binds again.
    step(&mut s, Input::Resolved(other.clone()));
    step(
        &mut s,
        Input::Connected {
            agent: id.clone(),
            session: session(&id),
        },
    );
    for key in [key, other] {
        step(
            &mut s,
            Input::Prompt {
                key,
                prompt: PromptKind::Permissions {
                    summary: "write".into(),
                },
                choices: vec![PromptChoice::Deny],
            },
        );
    }
    assert_eq!(s.prompts().count(), 2);
}

#[test]
fn only_agents_terax_can_see_count_as_running() {
    let disk = Disk::default();
    let mut s = state();
    let id = start(&mut s, None);
    assert_eq!(s.summary().running, 1);
    s.save(&disk).unwrap();
    let mut s = State::load(&disk, 20).unwrap();
    assert_eq!(s.summary().running, 0);
    step(
        &mut s,
        Input::Connected {
            agent: id.clone(),
            session: session(&id),
        },
    );
    assert_eq!(s.summary().running, 1);
}
