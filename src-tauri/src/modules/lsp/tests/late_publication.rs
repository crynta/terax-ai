use super::*;

#[test]
fn closing_owner_during_start_kills_late_publication() {
    let state = crate::modules::lsp::LspState::default();
    state.reserve(42, "editor".to_owned(), None).unwrap();
    state.close_window("editor");

    let mut cmd = Command::new("/bin/sleep");
    cmd.arg("30");
    let child = Arc::new(SharedChild::spawn(&mut cmd).expect("spawn"));
    state.publish(
        42,
        Arc::new(LspSession {
            child: child.clone(),
            stdin: Mutex::new(None),
        }),
    );

    assert!(child
        .wait_deadline(Instant::now() + Duration::from_secs(2))
        .unwrap()
        .is_some());
    assert!(state.session("editor", 42).unwrap().is_none());
}
