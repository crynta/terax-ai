use super::*;
use std::sync::mpsc as std_mpsc;

#[test]
fn codex_native_done_never_requests_managed_review_even_on_late_registration() {
    use terax_state::agents::{managed::ManagedRegistration, reducer::ModelEvent, WindowAgents};
    for late in [true, false] {
        let mut model = WindowAgents::default();
        model.open(1, Some(7), Some(3));
        let registration = || ManagedRegistration {
            leaf_id: 7,
            tab_id: 3,
            session_id: "chat".into(),
            task: "check".into(),
            cwd: None,
            max_rounds: None,
        };
        if !late {
            model.register_managed(registration());
        }
        let mut detector = AgentDetector::new();
        let mut session = None;
        detector.process(
            b"\x1b]7501;state=working:app=codex\x07\x1b]7501;state=done:app=codex\x07",
            |signal| {
                if let Signal::Transition(t) = signal {
                    let (kind, agent) = model_signal(&t);
                    let update = model.apply(
                        1,
                        ModelEvent::Signal {
                            id: 1,
                            kind,
                            agent,
                            at: 1,
                        },
                        1,
                    );
                    assert!(!update.review_queued);
                    session = Some(update.entities.upsert["1"]["session"].clone());
                }
            },
        );
        assert_eq!(session.unwrap()["state"], "done");
        if late {
            assert!(
                !model
                    .register_running_managed(1, registration())
                    .unwrap()
                    .review_queued
            );
        }
        assert!(model.take_reviews("chat").1.is_empty());
    }
}

#[test]
fn pty_reader_supplies_agent_inputs_before_session_close() {
    let (events, received) = std_mpsc::channel();
    let exit = events.clone();
    let (titles, received_titles) = std_mpsc::channel();
    let session = spawn_with(
        Host {
            id: 1,
            owner: Arc::from("main"),
            hub: Hub::new(),
            class: PresentationClass::Focused,
            signal: Arc::new(move |transition| {
                let (kind, agent) = model_signal(&transition);
                events.send(Some((kind, agent.map(str::to_owned)))).unwrap();
            }),
            title: Box::new(move |text| titles.send(text).unwrap()),
            notify: Arc::new(|_| {}),
            pane_id: Some(7),
            link: AgentLink::new(),
            close_agent: Some(Arc::new(move |_| {
                let _ = exit.send(None);
            })),
            commit_open: None,
            reap: Box::new(|| {}),
            colors: None,
            #[cfg(feature = "native-vt")]
            native: None,
        },
        PtySize::default(),
        || {
            let mut shell = CommandBuilder::new("/bin/sh");
            shell.arg("-c");
            shell.arg(concat!(
                r"printf '\033]133;C;codex\007\033]0;shell title\007\033[?2004h",
                r"\033]0;Check cache\007\033]2;Check cache\007",
                r"\033]777;notify;Terax;codex;attention\007",
                r"\033]777;notify;Terax;codex;working\007",
                r"\033]777;notify;Terax;codex;finished\007",
                r"\033]133;D;0\007'",
            ));
            Ok(shell)
        },
    )
    .unwrap();
    let expected = [
        Some((SignalKind::Started, Some("codex".into()))),
        Some((SignalKind::Attention, None)),
        Some((SignalKind::Working, None)),
        Some((SignalKind::Finished, None)),
        Some((SignalKind::Exited, None)),
        None,
    ];
    for event in expected {
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            event
        );
    }
    assert_eq!(
        received_titles.try_iter().collect::<Vec<_>>(),
        ["Check cache"]
    );
    session.close_output();
}
