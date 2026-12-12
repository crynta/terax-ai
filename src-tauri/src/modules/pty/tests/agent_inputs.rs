use super::*;
use std::sync::mpsc as std_mpsc;

#[test]
fn pty_reader_supplies_agent_inputs_before_session_close() {
    let (events, received) = std_mpsc::channel();
    let exit = events.clone();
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
            notify: Arc::new(|_| {}),
            pane_id: Some(7),
            link: AgentLink::new(),
            close_agent: Some(Arc::new(move || {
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
                r"printf '\033]133;C;codex\007",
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
    session.close_output();
}
