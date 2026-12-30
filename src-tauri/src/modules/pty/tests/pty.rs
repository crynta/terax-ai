use super::session::{spawn_with, Host};
use super::*;
use portable_pty::CommandBuilder;
use std::time::{Duration, Instant};

fn open(state: &Arc<PtyState>, id: u32, owner: &str) -> Arc<Session> {
    open_in_pane(state, id, owner, None)
}

fn open_in_pane(state: &Arc<PtyState>, id: u32, owner: &str, pane_id: Option<u32>) -> Arc<Session> {
    open_terminal(state, id, owner, pane_id, None)
}

fn open_terminal(
    state: &Arc<PtyState>,
    id: u32,
    owner: &str,
    pane_id: Option<u32>,
    tab: Option<u32>,
) -> Arc<Session> {
    let reaper = state.clone();
    let session = spawn_with(
        Host {
            id,
            owner: Arc::from(owner),
            hub: state.hub.clone(),
            class: PresentationClass::Hidden,
            signal: Arc::new(|_| {}),
            title: Box::new(|_| {}),
            notify: Arc::new(|_| {}),
            pane_id,
            link: agent_detect::AgentLink::new(),
            close_agent: None,
            commit_open: None,
            reap: Box::new(move || {
                if let Some(session) = reaper.take(id) {
                    session::drop_session(session);
                }
            }),
            colors: None,
            #[cfg(feature = "native-vt")]
            native: tab.map(|_| native::NativeModel::new(80, 24, None, false).unwrap()),
        },
        PtySize::default(),
        || {
            let mut command = CommandBuilder::new("/bin/sh");
            command.arg("-c");
            command.arg("sleep 30");
            Ok(command)
        },
    )
    .unwrap();
    if let Some(tab) = tab {
        session.tab.set(tab).unwrap();
    }
    state.sessions.write().unwrap().insert(id, session.clone());
    session
}

fn wait_for(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn presentation_batches_are_bounded_at_the_boundary() {
    assert!(check_presentation_batch(&[]).is_ok());
    assert!(check_presentation_batch(&vec![1; MAX_PRESENTATION_BATCH]).is_ok());
    assert!(check_presentation_batch(&vec![1; MAX_PRESENTATION_BATCH + 1]).is_err());
}

#[cfg(feature = "native-vt")]
#[test]
fn the_next_page_claims_only_its_live_workspace_terminal() {
    let state = Arc::new(PtyState::default());
    let previous = open_terminal(&state, 1, "main", Some(7), Some(4));
    let live = open_terminal(&state, 2, "main", Some(7), Some(4));
    let removed = open_terminal(&state, 3, "main", Some(8), Some(5));
    let other = open_terminal(&state, 4, "other", Some(7), Some(4));
    state.reset_webview("main");
    let (version, mut stale) = state.prepare_page(|tab, pane| (tab, pane) == (4, 7));
    stale.sort();
    assert_eq!(stale, [1, 3]);
    state.reap_orphans(stale);
    assert!(previous.queue_closed());
    assert!(removed.queue_closed());
    assert!(!live.queue_closed());
    assert!(!other.queue_closed());
    assert!(state.prepare_page(|_, _| false).1.is_empty());

    let (send, receive) = std::sync::mpsc::channel();
    state.hub.submit(Command::OpenStream {
        label: Arc::from("main"),
        reply: Box::new(move |result| send.send(result.is_ok()).unwrap()),
    });
    assert!(receive.recv_timeout(Duration::from_secs(5)).unwrap());
    let claim = |page, tab, native| {
        state
            .page
            .lock()
            .unwrap()
            .claim(&state, page, tab, 7, PresentationClass::Focused, native)
    };
    assert!(claim(None, 4, true).is_err());
    assert!(claim(Some(version - 1), 4, true).is_err());
    assert!(claim(Some(version), 5, true).is_err());
    assert_eq!(
        claim(Some(version), 4, false).err().as_deref(),
        Some("This pane still has a native terminal")
    );
    assert!(!live.queue_closed());
    let (id, restored) = claim(Some(version), 4, true).unwrap().unwrap();
    assert_eq!(id, 2);
    assert!(Arc::ptr_eq(&live, &restored));
    assert!(claim(Some(version), 4, true).unwrap().is_none());
    state.close_waiting(&[7]);
    assert!(!live.queue_closed());
    state.destroy_webview("main");
    assert!(live.queue_closed());
    assert!(!other.queue_closed());
    state.destroy_webview("other");
}

#[cfg(feature = "native-vt")]
#[test]
fn an_exited_shell_does_not_block_an_adapted_retry() {
    let state = Arc::new(PtyState::default());
    let shell = open_terminal(&state, 1, "main", Some(7), Some(4));
    state.reset_webview("main");
    let (version, stale) = state.prepare_page(|_, _| true);
    assert!(stale.is_empty());
    shell.finished.store(true, Ordering::Release);
    let result = state.page.lock().unwrap().claim(
        &state,
        Some(version),
        4,
        7,
        PresentationClass::Focused,
        false,
    );
    state.destroy_webview("main");
    assert!(result.unwrap().is_none());
}

#[cfg(feature = "native-vt")]
#[test]
fn a_hidden_terminal_can_close_before_it_is_shown_again() {
    let state = Arc::new(PtyState::default());
    let terminal = open_terminal(&state, 1, "main", Some(7), Some(4));
    state.reset_webview("main");
    let (page, _) = state.prepare_page(|_, _| true);
    state.reset_webview("main");
    assert!(state.page.lock().unwrap().check(Some(page)).is_err());
    assert!(state.prepare_page(|_, _| true).1.is_empty());
    state.close_waiting(&[8]);
    assert!(!terminal.queue_closed());
    state.close_waiting(&[7]);
    assert!(terminal.queue_closed());
    assert!(state.sessions.read().unwrap().is_empty());
}

#[cfg(feature = "native-vt")]
#[test]
fn reloading_keeps_the_native_workspace_terminal_alive() {
    let state = Arc::new(PtyState::default());
    let terminal = open_terminal(&state, 1, "main", Some(7), Some(4));
    let legacy = open_in_pane(&state, 2, "main", Some(8));

    state.reset_webview("main");
    let still_live = !terminal.queue_closed();
    assert!(legacy.queue_closed());
    state.destroy_webview("main");
    assert!(terminal.queue_closed());
    assert!(still_live);
}

#[test]
fn reloading_a_page_stops_its_terminals_streaming_but_leaves_them_for_pty_close_all() {
    let state = Arc::new(PtyState::default());
    let main = open(&state, 1, "main");
    let other = open(&state, 2, "settings");
    state.reset_webview("main");
    wait_for("main's output to close", || main.queue_closed());
    assert!(!other.queue_closed());
    // Both sessions are still registered: only pty_close_all reaps them.
    assert_eq!(state.sessions.read().unwrap().len(), 2);
    for id in [1, 2] {
        if let Some(session) = state.take(id) {
            reap(id, session, "test cleanup");
        }
    }
}

#[test]
fn closing_all_ptys_spares_other_webviews_and_drops_only_the_callers_opens() {
    let state = Arc::new(PtyState::default());
    let main = open(&state, 1, "main");
    open(&state, 2, "settings");
    state
        .begin_open(3, Arc::from("main"), None, || true)
        .unwrap();
    state
        .begin_open(4, Arc::from("settings"), None, || true)
        .unwrap();

    assert_eq!(state.close_all("main"), 1);
    {
        let sessions = state.sessions.read().unwrap();
        assert!(!sessions.contains_key(&1));
        assert!(sessions.contains_key(&2));
    }
    {
        let pending = state.pending_opens.lock().unwrap();
        assert!(!pending.contains_key(&3));
        assert!(pending.contains_key(&4));
    }
    assert!(state
        .finish_open(3, &main, || panic!("published after close_all"))
        .is_err());

    state.pending_opens.lock().unwrap().remove(&4);
    if let Some(session) = state.take(2) {
        reap(2, session, "test cleanup");
    }
}

#[test]
fn opening_a_terminal_can_publish_without_blocking_a_concurrent_agent_read() {
    let state = Arc::new(PtyState::default());
    let session = open_in_pane(&state, 1, "main", Some(7));
    state.sessions.write().unwrap().remove(&1);
    state
        .begin_open(1, Arc::from("main"), Some(7), || true)
        .unwrap();
    let mut readable = false;
    state
        .finish_open(1, &session, || {
            readable = state
                .sessions
                .try_read()
                .is_ok_and(|map| !map.contains_key(&1));
            assert!(state.pending_opens.try_lock().is_err());
        })
        .unwrap();
    assert_eq!(state.pane_pty("main", 7), Some(1));
    state.close_all("main");
    assert!(readable);
}

#[tokio::test]
async fn erased_draft_stays_ineligible_until_a_confirmed_submit() {
    let state = Arc::new(PtyState::default());
    let session = open_in_pane(&state, 1, "main", Some(1));
    session.write(b"\r".to_vec()).await.unwrap();
    state.submitted(1);
    assert!(state.agent_input_clean(1));
    session.write(b"draft".to_vec()).await.unwrap();
    assert!(!state.agent_input_clean(1));
    session.write(vec![0x7f; 5]).await.unwrap();
    assert!(!state.agent_input_clean(1));
    session.write(b"\r".to_vec()).await.unwrap();
    assert!(!state.agent_input_clean(1));
    state.submitted(1);
    assert!(state.agent_input_clean(1));
    state.close_all("main");
    assert!(!state.agent_input_clean(1));
}

#[tokio::test]
async fn a_pane_resolves_to_its_newest_live_terminal_only() {
    let state = Arc::new(PtyState::default());
    let first = open_in_pane(&state, 1, "main", Some(7));
    let other = open_in_pane(&state, 2, "main", Some(8));
    let unbound = open(&state, 3, "main");
    assert_eq!(state.pane_target(7, Some(1)).map(|t| t.pty_id), Some(1));
    assert_eq!(state.pane_target(8, Some(2)).map(|t| t.pty_id), Some(2));
    assert!(state.pane_target(9, Some(3)).is_none());

    // A respawn in the same pane wins over the older terminal.
    let respawn = open_in_pane(&state, 4, "main", Some(7));
    let target = state.pane_target(7, Some(4)).unwrap();
    assert_eq!(target.pty_id, 4);
    assert_eq!(&*target.owner, "main");
    assert!(std::sync::Arc::ptr_eq(&target.link, &respawn.link));
    assert!(state.pane_target(7, Some(1)).is_none());

    // Window-local leaf ids can be identical.
    let second_window = open_in_pane(&state, 5, "second", Some(7));
    assert_eq!(&*state.pane_target(7, Some(4)).unwrap().owner, "main");
    assert_eq!(&*state.pane_target(7, Some(5)).unwrap().owner, "second");
    assert_eq!(state.pane_pty("main", 7), Some(4));
    assert_eq!(state.pane_pty("second", 7), Some(5));
    assert_eq!(state.pane_pty("unknown", 7), None);
    let (_stop, cancel) = tokio::sync::watch::channel(false);
    for (pane, pty) in [(7, 1), (7, 5), (8, 4)] {
        assert_eq!(
            state
                .write_owned("main", pane, pty, Vec::new(), cancel.clone())
                .await,
            Err("agent terminal is no longer available".into())
        );
    }

    // A closed or finished terminal is no longer reachable.
    drop(state.take(4));
    assert_eq!(state.pane_target(7, Some(1)).map(|t| t.pty_id), Some(1));
    first.finished.store(true, Ordering::Release);
    assert!(state.pane_target(7, Some(1)).is_none());
    let _ = (other, unbound, second_window);
    for id in [1, 2, 3, 5] {
        if let Some(session) = state.take(id) {
            reap(id, session, "test cleanup");
        }
    }
}

#[test]
fn provisional_pane_cleanup_disarms_only_its_own_pending_opens() {
    let state = PtyState::default();
    state
        .begin_open(1, Arc::from("main"), Some(9), || true)
        .unwrap();
    state
        .begin_open(2, Arc::from("main"), Some(10), || true)
        .unwrap();
    state
        .begin_open(3, Arc::from("other"), Some(9), || true)
        .unwrap();

    state.close_owned_pane("main", 9);
    let pending = state.pending_opens.lock().unwrap();
    assert!(!pending.contains_key(&1));
    assert!(pending.contains_key(&2));
    assert!(pending.contains_key(&3));
}

#[test]
fn reloading_a_page_invalidates_its_pending_opens_before_publication() {
    let state = Arc::new(PtyState::default());
    let session = open(&state, 1, "survivor");
    state
        .begin_open(2, Arc::from("main"), None, || true)
        .unwrap();
    state
        .begin_open(3, Arc::from("survivor"), None, || true)
        .unwrap();

    state.reset_webview("main");
    assert!(state
        .finish_open(2, &session, || panic!("published after reload"))
        .is_err());
    assert!(state.pending_opens.lock().unwrap().contains_key(&3));

    state.pending_opens.lock().unwrap().remove(&3);
    if let Some(session) = state.take(1) {
        reap(1, session, "test cleanup");
    }
}

#[test]
fn destroying_a_webview_invalidates_its_pending_opens_before_publication() {
    let state = Arc::new(PtyState::default());
    let session = open(&state, 1, "survivor");
    state
        .begin_open(2, Arc::from("main"), None, || true)
        .unwrap();
    state
        .begin_open(3, Arc::from("survivor"), None, || true)
        .unwrap();

    state.destroy_webview("main");
    assert!(state
        .finish_open(2, &session, || panic!("published after destruction"))
        .is_err());
    assert!(state
        .begin_open(4, Arc::from("main"), None, || false)
        .is_err());
    assert!(state.pending_opens.lock().unwrap().contains_key(&3));
    assert!(!state.sessions.read().unwrap().contains_key(&2));

    if let Some(session) = state.take(1) {
        reap(1, session, "test cleanup");
    }
}

#[test]
fn destroying_a_webview_closes_exactly_its_terminals() {
    let state = Arc::new(PtyState::default());
    let doomed = open(&state, 1, "main");
    let survivor = open(&state, 2, "settings");
    let pid = doomed.shell_pid as i32;
    drop(doomed);
    state.destroy_webview("main");
    assert!(state.sessions.read().unwrap().get(&1).is_none());
    assert!(state.sessions.read().unwrap().get(&2).is_some());
    wait_for("the shell to be killed", || unsafe {
        let mut status = 0;
        libc::waitpid(pid, &mut status, libc::WNOHANG) == pid || libc::kill(pid, 0) != 0
    });
    assert!(!survivor.queue_closed());
    if let Some(session) = state.take(2) {
        reap(2, session, "test cleanup");
    }
}
