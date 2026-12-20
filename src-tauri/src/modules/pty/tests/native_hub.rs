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
    // The webview repolls before the encoder has finished the requested frame.
    harness.poll(token, &[]);
    assert!(harness.frames().is_empty());
    assert!(queue
        .commit_native(first, vec![1; 20], harness.now)
        .is_some());
    harness.step();
    assert_eq!(harness.frames(), [(1, "native@0+20".into())]);
    harness.poll(token, &[]);
    assert!(harness.frames().is_empty());

    queue.finish_reading();
    queue.begin_exit(Duration::from_secs(30));
    queue.set_exit_code(0);
    harness.step();
    assert_eq!(harness.frames(), [(1, "sync".into())]);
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
fn native_output_coalesces_on_the_same_deadlines_as_adapted_output() {
    use crate::modules::pty::presentation::{
        INTERACTIVE_COALESCE, SUSTAINED_COALESCE, VISIBLE_COALESCE,
    };

    for (class, first, steady) in [
        (
            PresentationClass::Focused,
            INTERACTIVE_COALESCE,
            SUSTAINED_COALESCE,
        ),
        (
            PresentationClass::Visible,
            VISIBLE_COALESCE,
            VISIBLE_COALESCE,
        ),
    ] {
        let mut native = Harness::new();
        let native_token = native.open();
        let native_queue = register_native(&mut native, class);
        native.attach(native_token, &[1]);
        native.frames();
        // Clear initialization without affecting the last-send timestamp.
        let initial = native_queue
            .begin_native_capture(false, native.now)
            .unwrap();
        native_queue
            .commit_native(initial, Vec::new(), native.now)
            .unwrap();

        let mut adapted = Harness::new();
        let adapted_token = adapted.open();
        let queue = adapted.register(1, class);
        adapted.attach(adapted_token, &[1]);
        let mut acked = 0;
        for (index, interval) in std::iter::once(first)
            .chain(std::iter::repeat_n(steady, 24))
            .enumerate()
        {
            native_queue.dirty_native_output(native.now, 4);
            adapted.push(&queue, b"data");
            native.poll(native_token, &[ack(1, acked)]);
            adapted.step();
            let early = interval - Duration::from_micros(1);
            native.advance(early);
            adapted.advance(early);
            assert!(native.frames().is_empty());
            assert!(adapted.frames().is_empty());
            native.advance(Duration::from_micros(1));
            adapted.advance(Duration::from_micros(1));
            assert_eq!(native.frames(), [(1, "dirty".into())]);
            assert_eq!(adapted.frames(), [(1, format!("data@{acked}+4"))]);

            let ticket = native_queue
                .begin_native_capture(false, native.now)
                .unwrap();
            native_queue
                .commit_native(ticket, vec![0; 4], native.now)
                .unwrap();
            native.poll(native_token, &[]);
            assert_eq!(native.frames(), [(1, format!("native@{acked}+4"))]);
            acked += 4;
            adapted.poll(adapted_token, &[ack(1, acked)]);
            assert!(adapted.frames().is_empty());
            assert_eq!(acked, (index as u64 + 1) * 4);
        }
    }
}

#[test]
fn native_agent_replay_matches_adapted_coalescing() {
    fn replay(native: bool) -> (usize, usize, usize) {
        let mut h = Harness::new();
        let token = h.open();
        let class = PresentationClass::Focused;
        let queue = if native {
            register_native(&mut h, class)
        } else {
            h.register(1, class)
        };
        h.attach(token, &[1]);
        if native {
            h.frames(); // The initial show is outside the streaming measurement.
            let first = queue.begin_native_capture(false, h.now).unwrap();
            queue.commit_native(first, Vec::new(), h.now).unwrap();
            h.poll(token, &[]);
        }

        let (mut payloads, mut notices, mut syncs) = (0, 0, 0);
        let mut received = 0;
        let mut dirty = false;
        for ms in 1..=10_040 {
            h.now += Duration::from_millis(1);
            for period in [50, 80] {
                if ms <= 10_000 && ms % period == 0 {
                    if native {
                        queue.dirty_native_output(h.now, 6);
                    } else {
                        h.push(&queue, b"redraw");
                    }
                }
            }
            h.step();
            loop {
                let frames = h.frames();
                if frames.is_empty() {
                    break;
                }
                let end = queue.summary().sent;
                // The real webview issues its next poll before decoding the response.
                h.poll(token, &[ack(1, received)]);
                for (_, frame) in frames {
                    match frame.as_str() {
                        "dirty" => {
                            dirty = true;
                            notices += 1;
                        }
                        "sync" => {
                            h.request(Endpoint::Ack, token, &[ack(1, received)]);
                            syncs += 1;
                        }
                        _ => {
                            assert!(frame.starts_with("native@") || frame.starts_with("data@"));
                            received = end;
                            payloads += 1;
                        }
                    }
                }
                if dirty {
                    let ticket = queue.begin_native_capture(false, h.now).unwrap();
                    queue.commit_native(ticket, vec![0; 42], h.now).unwrap();
                    dirty = false;
                }
                h.step();
            }
        }
        (payloads, notices, syncs)
    }
    let adapted = replay(false);
    let native = replay(true);
    eprintln!("10s hub replay (payloads, notices, syncs) adapted={adapted:?} native={native:?}");
    assert_eq!(adapted, (250, 0, 0));
    assert_eq!(native, (250, 250, 0));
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

#[test]
fn replacing_a_picture_wakes_the_only_held_poll_before_the_keepalive() {
    use crate::modules::pty::native::NativeModel;

    let mut h = Harness::new();
    let token = h.open();
    let wake = Arc::new(Wake::default());
    let queue = Arc::new(OutputQueue::new(Some(wake.clone())));
    queue.enable_native();
    h.core.apply(
        Command::Register {
            id: 1,
            label: h.label(),
            queue: queue.clone(),
            class: PresentationClass::Focused,
        },
        h.now,
    );
    h.attach(token, &[1]);
    assert_eq!(h.frames(), [(1, "reset@0".into()), (1, "dirty".into())]);

    let mut model = NativeModel::new(40, 8, None, false).unwrap();
    model.resize(40, 8, 400, 160).unwrap();
    model.feed(b"\x1b_Ga=T,i=7,f=24,s=1,v=1;AAAA\x1b\\", &queue);
    model.capture(&queue, false).unwrap();
    h.now = Instant::now();
    h.poll(token, &[]);
    let end = queue.summary().sent;
    assert_eq!(h.frames(), [(1, format!("native@0+{end}"))]);
    h.poll(token, &[ack(1, end)]);
    assert_eq!(h.frames(), [(1, "dirty".into())]);

    // The page repolls before serving the tick. Drain earlier notifications
    // so only the stale upload can wake the sleeping hub.
    h.poll(token, &[]);
    assert_eq!(h.step(), Some(h.now + KEEPALIVE));
    assert!(h.frames().is_empty());
    model.feed(b"\x1b_Ga=T,i=7,f=24,s=1,v=1;/wAA\x1b\\", &queue);
    wake.wait(Some(Duration::ZERO));
    model.capture(&queue, false).unwrap();
    let start = Instant::now();
    wake.wait(Some(Duration::from_secs(2)));
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "stale upload did not wake the hub"
    );
    h.now = Instant::now();
    h.step();
    assert_eq!(
        h.frames(),
        [(1, format!("reset@{end}")), (1, "dirty".into())]
    );
}
