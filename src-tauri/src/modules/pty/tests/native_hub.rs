use super::*;

fn register_native(harness: &mut Harness, class: PresentationClass) -> Arc<OutputQueue> {
    let queue = Arc::new(OutputQueue::new(None));
    queue.enable_native();
    harness.core.apply(
        Command::Register {
            id: 1,
            label: harness.label(),
            queue: queue.clone(),
            class,
        },
        harness.now,
    );
    queue
}

#[test]
fn a_lost_final_native_response_recovers_at_a_reset_boundary_without_new_shell_output() {
    let mut harness = Harness::new();
    let token = harness.open();
    let queue = register_native(&mut harness, PresentationClass::Focused);
    harness.attach(token, &[1]);
    assert_eq!(
        harness.frames(),
        [(1, "reset@0".into()), (1, "dirty".into())]
    );
    let first = queue.begin_native_capture(false, harness.now).unwrap();
    assert!(first.full);
    assert!(queue
        .commit_native(first, vec![1; 20], harness.now)
        .is_some());
    harness.poll(token, &[]);
    assert_eq!(harness.frames(), [(1, "native@0+20".into())]);
    harness.poll(token, &[]);
    assert_eq!(harness.frames(), [(1, "sync".into())]);

    queue.finish_reading();
    queue.begin_exit(Duration::from_secs(30));
    queue.set_exit_code(0);
    let refresh = queue.begin_native_capture(true, harness.now).unwrap();
    assert!(refresh.full);
    assert!(queue
        .commit_native(refresh, vec![2; 16], harness.now)
        .is_some());
    assert_eq!(queue.acknowledge(17), Ok(false), "stale ACK is retired");
    harness.poll(token, &[]);
    assert_eq!(
        harness.frames(),
        [(1, "reset@20".into()), (1, "native@20+16".into())]
    );
    harness.poll(token, &[ack(1, 36)]);
    assert_eq!(harness.frames(), [(1, "exit 0".into())]);
}

#[test]
fn occlusion_discards_pending_native_chunks_and_show_requests_a_single_full_frame() {
    let mut harness = Harness::new();
    let token = harness.open();
    let queue = register_native(&mut harness, PresentationClass::Focused);
    harness.attach(token, &[1]);
    harness.frames();
    let ticket = queue.begin_native_capture(false, harness.now).unwrap();
    assert!(queue
        .commit_native(ticket, vec![0; PER_PTY_RESPONSE_BYTES + 16], harness.now)
        .is_some());
    harness.poll(token, &[]);
    assert!(queue.summary().pending_len > 0);
    let sent = queue.summary().sent;
    harness.frames();

    harness.core.apply(
        Command::WindowHidden {
            label: harness.label(),
            hidden: true,
        },
        harness.now,
    );
    queue.dirty_native(harness.now);
    harness.poll(token, &[]);
    assert!(harness.frames().is_empty());
    assert!(queue.begin_native_capture(true, harness.now).is_none());
    assert_eq!(queue.summary().pending_len, 0);
    assert_eq!(queue.summary().in_flight_bytes, 0);
    harness.core.apply(
        Command::WindowHidden {
            label: harness.label(),
            hidden: false,
        },
        harness.now,
    );
    harness.step();
    assert_eq!(
        harness.frames(),
        [(1, format!("reset@{sent}")), (1, "dirty".into())]
    );
    harness.poll(token, &[]);
    assert!(harness.frames().is_empty());
    let ticket = queue.begin_native_capture(false, harness.now).unwrap();
    assert!(ticket.full);
    assert!(queue
        .commit_native(ticket, vec![1; 16], harness.now)
        .is_some());
    harness.step();
    assert_eq!(harness.frames(), [(1, format!("native@{sent}+16"))]);
}
