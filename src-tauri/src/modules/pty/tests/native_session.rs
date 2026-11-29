use super::*;
use crate::modules::pty::native::NativeModel;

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
        let model = session.native.as_ref().unwrap().lock().unwrap();
        if model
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
        drop(model);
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
