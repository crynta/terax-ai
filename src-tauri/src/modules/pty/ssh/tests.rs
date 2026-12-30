use super::*;
use crate::modules::pty::hub::{Command, Hub};
use std::sync::mpsc;
use std::time::Duration;

fn open_stream(hub: &Hub) -> u64 {
    let (send, receive) = mpsc::channel();
    hub.submit(Command::OpenStream {
        label: MAIN.into(),
        reply: Box::new(move |token| send.send(token).unwrap()),
    });
    receive
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap()
}

fn project() -> Arc<Workspace> {
    Arc::new(Workspace::new("dev".into(), "/project".into()).unwrap())
}

#[test]
fn only_the_main_stream_can_start_a_remote_terminal() {
    let hub = Hub::default();
    let token = open_stream(&hub);
    let stream = format!("{token:016x}");
    assert_eq!(registry::authorize(&hub, MAIN, &stream), Ok(token));
    assert!(registry::authorize(&hub, "settings", &stream).is_err());
    assert!(registry::authorize(&hub, MAIN, &stream[1..]).is_err());
    open_stream(&hub);
    assert!(registry::authorize(&hub, MAIN, &stream).is_err());
}

#[test]
fn a_replaced_stream_cancels_the_pending_open() {
    let connections = Connections::new(Hub::default());
    let first = open_stream(&connections.hub);
    let original = project();
    connections.reserve(7, first, original.clone()).unwrap();
    let next = open_stream(&connections.hub);
    assert!(connections.pending(7).is_err());
    assert!(connections.reserve(8, first, project()).is_err());
    connections.reserve(9, next, project()).unwrap();
    connections.discard_stale();
    assert!(original.ensure_live().is_err());
    assert!(connections.close(9, first).is_err());
    assert!(connections.pending(9).is_ok());
    assert_eq!(connections.clear(), 1);
    assert_eq!(connections.clear(), 0);
}

#[test]
fn closing_the_window_while_building_never_starts_the_client() {
    let connections = Connections::new(Hub::default());
    let token = open_stream(&connections.hub);
    let root = project();
    connections.reserve(1, token, root.clone()).unwrap();
    let result = launch(
        connections.clone(),
        1,
        root,
        size(80, 24).unwrap(),
        None,
        || {
            connections.clear();
            Ok(CommandBuilder::new("unreachable"))
        },
    );
    assert_eq!(result, Err(CLOSED.to_string()));
}

fn shell() -> CommandBuilder {
    #[cfg(windows)]
    let command = CommandBuilder::new("cmd.exe");
    #[cfg(not(windows))]
    let command = CommandBuilder::new("/bin/sh");
    command
}

fn start_local(state: &PtyState, id: u32) {
    let host = Host {
        id,
        owner: MAIN.into(),
        hub: state.hub.clone(),
        class: PresentationClass::Focused,
        signal: Arc::new(|_| {}),
        title: Box::new(|_| {}),
        notify: Arc::new(|_| {}),
        pane_id: Some(5),
        link: Arc::default(),
        close_agent: None,
        commit_open: None,
        reap: Box::new(|| {}),
        colors: None,
        #[cfg(feature = "native-vt")]
        native: None,
    };
    state.begin_open(id, MAIN.into(), Some(5), || true).unwrap();
    let local = session::spawn_with(host, size(80, 24).unwrap(), || Ok(shell())).unwrap();
    state.finish_open(id, &local, || {}).unwrap();
}

#[test]
fn reusing_a_pane_does_not_make_an_ssh_process_a_local_shell() {
    let state = PtyState::default();
    let connections = Connections::new(state.hub.clone());
    let first = open_stream(&connections.hub);
    let root = project();
    connections.reserve(1, first, root.clone()).unwrap();
    launch(
        connections.clone(),
        1,
        root.clone(),
        size(80, 24).unwrap(),
        None,
        || Ok(shell()),
    )
    .unwrap();
    start_local(&state, 2);
    assert_eq!(state.pane_pty(MAIN, 5), Some(2));
    assert!(state.pane_target(5, Some(1)).is_none());
    assert!(connections.session(2, first).is_err());
    state.close_owned_pane(MAIN, 5);
    start_local(&state, 3);
    assert_eq!(state.pane_pty(MAIN, 5), Some(3));
    assert!(state.pane_target(5, Some(2)).is_none());
    assert!(state.take(1).is_none());
    let session = connections.session(1, first).unwrap();
    assert_eq!(session.pane_id, None);
    session.resize(size(120, 26).unwrap()).unwrap();
    let current = open_stream(&connections.hub);
    assert!(connections.session(1, first).is_err());
    assert!(connections.session(1, current).is_err());
    connections.discard_stale();
    assert!(root.ensure_live().is_err());
    assert_eq!(state.pane_pty(MAIN, 5), Some(3));
    state.close_owned_pane(MAIN, 5);
    assert_eq!(connections.clear(), 0);
}
