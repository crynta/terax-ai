use super::*;
use crate::modules::pty::native::{NativeIntent, NativeModel};

#[test]
fn a_hidden_real_pty_replies_without_visiting_the_webview_and_renders_on_show() {
    let hub = Hub::new();
    let frontend = Frontend::open(&hub, "main");
    let (mut host, reaped) = host(1, &hub);
    host.class = PresentationClass::Hidden;
    let size = PtySize {
        rows: 4,
        cols: 12,
        pixel_width: 0,
        pixel_height: 0,
    };
    host.native = Some(NativeModel::new(size.cols, size.rows, None, false).unwrap());
    let session = spawn_with(host, size, || {
        Ok(sh(
            "stty raw -echo; printf '\\033[6n'; reply=$(dd bs=1 count=6 2>/dev/null); \
         if [ \"$reply\" != \"$(printf '\\033[1;1R')\" ]; then exit 9; fi; \
         printf 'READY'; dd bs=1 count=1 of=/dev/null 2>/dev/null",
        ))
    })
    .unwrap();

    // The shell must consume the native parser's reply before any frame is
    // requested. Its next output remains readable from the hidden model.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let slot = session.native.as_ref().unwrap().model.lock();
        if slot
            .as_ref()
            .unwrap()
            .terminal
            .text(
                terax_vt::Cell { row: 0, col: 0 },
                terax_vt::Cell { row: 0, col: 4 },
            )
            .unwrap()
            == b"READY"
        {
            break;
        }
        drop(slot);
        thread::sleep(Duration::from_millis(5));
    }
    let poll = |acks| {
        let (tx, rx) = std_mpsc::channel();
        hub.submit(Command::Request {
            label: frontend.label.clone(),
            endpoint: Endpoint::Poll,
            request: StreamRequest {
                token: frontend.token,
                acks,
            },
            reply: Box::new(ChannelReply(tx)),
        });
        let (status, body) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(status, 200);
        body
    };
    assert_eq!(session.output.summary().sent, 0);
    hub.submit(Command::SetPresentation {
        label: frontend.label.clone(),
        ids: vec![1],
        class: PresentationClass::Focused,
        seq: 1,
    });
    assert_eq!(
        decode_frames(&poll(vec![Ack { id: 1, bytes: 0 }])).unwrap(),
        [
            Frame::NativeReset { id: 1, offset: 0 },
            Frame::NativeDirty { id: 1 }
        ]
    );

    session.native_tick(false);
    let body = poll(Vec::new());
    let decoded = decode_frames(&body).unwrap();
    let [Frame::Native {
        offset: 0, payload, ..
    }] = decoded.as_slice()
    else {
        panic!("expected a native frame: {decoded:?}");
    };
    assert_eq!(&payload[4..8], b"TVT\x01");
    assert_eq!(
        u32::from_le_bytes(payload[14..18].try_into().unwrap()),
        2,
        "initial GPU glyph epoch"
    );
    assert_eq!(
        u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize,
        payload.len()
    );
    assert_ne!(
        u16::from_le_bytes(payload[8..10].try_into().unwrap()) & 1,
        0
    );
    // Each of the five distinct ASCII glyphs occupies one glyph table entry.
    let glyphs = u32::from_le_bytes(payload[28..32].try_into().unwrap());
    assert_eq!(glyphs, 5);
    let text: Vec<_> = payload[42..42 + glyphs as usize * 16]
        .as_chunks::<16>()
        .0
        .iter()
        .map(|glyph| glyph[12])
        .collect();
    assert_eq!(text, b"READY");

    tauri::async_runtime::block_on(session.write(vec![b'x'])).unwrap();
    let mut end = payload.len() as u64;
    loop {
        let body = poll(vec![Ack { id: 1, bytes: end }]);
        let frames = decode_frames(&body).unwrap();
        if frames
            .iter()
            .any(|frame| matches!(frame, Frame::Exit { id: 1, code: 0 }))
        {
            break;
        }
        assert!(!frames
            .iter()
            .any(|frame| matches!(frame, Frame::Exit { .. })));
        for frame in frames {
            match frame {
                Frame::NativeDirty { .. } => session.native_tick(false),
                Frame::Native {
                    offset, payload, ..
                } => {
                    assert_eq!(offset, end);
                    end += payload.len() as u64;
                }
                Frame::Sync { .. } => {}
                other => panic!("unexpected frame {other:?}"),
            }
        }
    }
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn a_shell_that_exits_hidden_reports_exit_without_presenting_a_frame() {
    let hub = Hub::new();
    let mut frontend = Frontend::open(&hub, "main");
    let (mut host, reaped) = host(1, &hub);
    host.class = PresentationClass::Hidden;
    let size = PtySize {
        rows: 4,
        cols: 12,
        pixel_width: 0,
        pixel_height: 0,
    };
    host.native = Some(NativeModel::new(size.cols, size.rows, None, false).unwrap());
    let session = spawn_with(host, size, || Ok(sh("printf 'last'; exit 3"))).unwrap();
    let payloads = frontend.poll_once(1, vec![Ack { id: 1, bytes: 0 }]);
    assert_eq!(frontend.exit, Some(3));
    assert!(payloads.is_empty());
    assert_eq!(session.output.summary().sent, 0);
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(session.finished.load(Ordering::Acquire));
}

#[test]
fn init_error_and_panic_have_a_fallback_signal() {
    let error = init_native(|| NativeModel::new(0, 4, None, false)).err();
    assert_eq!(
        error.as_deref(),
        Some("native terminal initialization failed: Invalid native terminal dimensions")
    );
    let panic = init_native(|| panic!("injected init panic")).err();
    assert_eq!(
        panic.as_deref(),
        Some("native terminal initialization failed: terminal panicked")
    );
}

#[test]
fn native_faults_close_only_the_failed_pane_and_leave_the_stream_alive() {
    let hub = Hub::new();
    let frontend = Frontend::open(&hub, "main");
    let size = PtySize {
        rows: 4,
        cols: 12,
        pixel_width: 0,
        pixel_height: 0,
    };
    let (mut affected, reaped) = host(1, &hub);
    affected.class = PresentationClass::Hidden;
    let mut model = NativeModel::new(size.cols, size.rows, None, false).unwrap();
    model
        .terminal
        .set_clipboard_writer(|_| panic!("injected clipboard callback panic"));
    affected.native = Some(model);
    // Read input before emitting the callback so the test can also check that
    // a rejected native request leaves the pane usable.
    let affected = spawn_with(affected, size, || {
        Ok(sh(
            "read start; printf '\\033]52;c;aGVsbG8=\\007'; read end",
        ))
    })
    .unwrap();
    let (mut unaffected, peer_reaped) = host(2, &hub);
    unaffected.class = PresentationClass::Hidden;
    unaffected.native = Some(NativeModel::new(size.cols, size.rows, None, false).unwrap());
    let unaffected = spawn_with(unaffected, size, || {
        Ok(sh("read start; printf 'healthy'; read end"))
    })
    .unwrap();

    assert_eq!(
        affected.resize(PtySize { cols: 0, ..size }).unwrap_err(),
        "Invalid native terminal dimensions"
    );
    assert!(affected.output.summary().failure.is_none());
    tauri::async_runtime::block_on(affected.write(b"start\n".to_vec())).unwrap();
    let mut acks = vec![Ack { id: 1, bytes: 0 }, Ack { id: 2, bytes: 0 }];
    let mut failures = 0;
    loop {
        let (tx, rx) = std_mpsc::channel();
        hub.submit(Command::Request {
            label: frontend.label.clone(),
            endpoint: Endpoint::Poll,
            request: StreamRequest {
                token: frontend.token,
                acks: std::mem::take(&mut acks),
            },
            reply: Box::new(ChannelReply(tx)),
        });
        let (status, body) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(status, 200);
        let mut exited = false;
        for frame in decode_frames(&body).unwrap() {
            match frame {
                Frame::Failed { id: 1, reason } => {
                    assert_eq!(reason, "Native terminal failed");
                    failures += 1;
                    // A presentation update cannot reactivate the failed queue.
                    affected.output.set_native_visible(true, Instant::now());
                    assert!(!affected.output.summary().native_needs_frame);
                }
                Frame::Exit { id: 1, code: -1 } => exited = true,
                other => panic!("unexpected frame {other:?}"),
            }
        }
        if exited {
            break;
        }
    }
    assert_eq!(failures, 1);
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        affected.native.as_ref().unwrap().run("test", |_| {
            panic!("failed pane must never reenter Ghostty");
        }),
        Err::<(), _>("Native terminal failed".into())
    );

    tauri::async_runtime::block_on(unaffected.write(b"start\n".to_vec())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let text = unaffected
            .native_intent(NativeIntent::Tail { lines: 4 })
            .unwrap()
            .unwrap();
        if text.contains("healthy") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "peer pane failed to parse output"
        );
        thread::sleep(Duration::from_millis(5));
    }

    // A native error is also fatal, including when no Rust panic occurs.
    let failed = unaffected.native.as_ref().unwrap().run("capture", |_| {
        Err::<(), _>(NativeFailure::fault("injected capture error"))
    });
    assert_eq!(failed.unwrap_err(), "Native terminal failed");
    assert_eq!(
        unaffected.output.summary().failure,
        Some("Native terminal failed")
    );
    // Only waiter completion needs to be checked here. Its exit has no
    // outstanding frame bytes and completion releases it after close.
    unaffected.close_output();
    peer_reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
#[ignore = "release native key-to-PTY-echo timing, run alone"]
fn five_large_picture_echo() {
    use crate::modules::pty::native_input::NativeInput;
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 2000, 2000);
    encoder.set_color(png::ColorType::Rgb);
    let mut raw = Vec::with_capacity(12_000_000);
    for y in 0..2000 {
        for x in 0..2000 {
            raw.extend_from_slice(if x < 400 {
                &[35, 41, 49]
            } else if y % 28 < 13 && x % 9 < 6 && (x / 9 + y / 28) % 13 < 9 {
                &[210, 209, 225]
            } else {
                &[23, 27, 34]
            });
        }
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&raw)
        .unwrap();
    let encoded = STANDARD.encode(png);
    let dir = tempfile::tempdir().unwrap();
    let mut command=sh("stty raw -echo; printf R; for f do dd bs=1 count=1 of=/dev/null 2>/dev/null; cat \"$f\"; dd bs=1 count=1 2>/dev/null; done; dd bs=1 count=1 of=/dev/null 2>/dev/null");
    command.arg("echo-test");
    for id in 1..=5 {
        let file = dir.path().join(id.to_string());
        std::fs::write(
            &file,
            format!("\x1b_Ga=T,q=2,i={id},C=1,c=20,r=8,f=100;{encoded}\x1b\\"),
        )
        .unwrap();
        command.arg(file);
    }
    let hub = Hub::new();
    let mut frontend = Frontend::open(&hub, "main");
    let (mut host, reaped) = host(1, &hub);
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 800,
        pixel_height: 480,
    };
    host.class = PresentationClass::Hidden;
    let mut model = NativeModel::new(80, 24, None, true).unwrap();
    model.terminal.resize_pixels(80, 24, 800, 480).unwrap();
    host.native = Some(model);
    let session = spawn_with(host, size, || Ok(command)).unwrap();
    let pane = session.native.as_ref().unwrap();
    let wait_for = |col, text: &str| {
        let now = Instant::now();
        loop {
            let value = pane
                .model
                .lock()
                .as_ref()
                .unwrap()
                .terminal
                .cell_text(terax_vt::Cell { col, row: 0 })
                .unwrap();
            if value == text {
                break;
            }
            assert!(
                now.elapsed() < Duration::from_secs(5),
                "cell {col}: {value:?}"
            );
            thread::sleep(Duration::from_micros(100));
        }
    };
    wait_for(0, "R");
    let mut samples = Vec::new();
    for col in 1..=5 {
        tauri::async_runtime::block_on(session.write(vec![b'g'])).unwrap();
        // Queue the native key during decode, not before the fixture starts.
        thread::sleep(Duration::from_millis(4));
        let start = Instant::now();
        tauri::async_runtime::block_on(session.write_native(NativeInput::Key {
            key: 43,
            action: 1,
            mods: 0,
            utf8: Some("x".into()),
            unshifted_codepoint: Some(120),
            fallback: None,
        }))
        .unwrap();
        wait_for(col, "x");
        samples.push(start.elapsed());
    }
    let mut bridge = terax_vt::RenderBridge::new().unwrap();
    let mut slot = pane.model.lock();
    let frame = bridge
        .capture(&mut slot.as_mut().unwrap().terminal)
        .unwrap();
    assert_eq!(u32::from_le_bytes(frame.images[..4].try_into().unwrap()), 5);
    println!(
        "Five 4 MP key echoes {samples:?}, binary bytes {}",
        frame.images.len() + frame.uploads.remaining()
    );
    drop(slot);
    tauri::async_runtime::block_on(session.write(vec![b'e'])).unwrap();
    frontend.poll_once(1, vec![Ack { id: 1, bytes: 0 }]);
    assert_eq!(frontend.exit, Some(0));
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}
