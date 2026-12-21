#[cfg(target_os = "linux")]
#[test]
#[ignore = "private headless native VT measurement"]
fn native_metadata_pair() {
    use crate::modules::pty::queue::NativeControl;

    const WARMUP: usize = 32;
    const SAMPLES: usize = 128;

    fn process_ticks() -> u64 {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let mut fields = stat.rsplit_once(')').unwrap().1.split_whitespace().skip(11);
        let user: u64 = fields.next().unwrap().parse().unwrap();
        user + fields.next().unwrap().parse::<u64>().unwrap()
    }

    fn quiet(queue: &OutputQueue) -> u64 {
        let state = queue.summary();
        assert!(!state.native_needs_frame);
        assert_eq!((state.pending_len, state.in_flight_bytes), (0, 0));
        assert_eq!(state.sent, state.acknowledged);
        assert_eq!(
            queue.native_control(Instant::now(), Focused, |_| panic!("extra control")),
            None
        );
        state.sent
    }

    fn word(bytes: &[u8], at: usize) -> usize {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
    }

    let mut model = NativeModel::new(80, 24, None, true).unwrap();
    let queue = OutputQueue::new(None);
    queue.enable_native();
    queue.set_native_visible(true, Instant::now());
    assert!(model
        .feed(b"\x1b]133;A\x07abcd\x1b]133;C\x07ef\x1b[?2004l", &queue)
        .is_empty());
    let mut bytes = Vec::new();
    let now = Instant::now();
    queue.native_control(now, Focused, |_| true);
    model.capture_at(&queue, false, now).unwrap();
    let (offset, n) = queue.take_into(&mut bytes, usize::MAX, now).unwrap();
    assert_eq!((offset, n), (0, word(&bytes, 0)));
    assert!(queue.acknowledge(n as u64).unwrap());
    quiet(&queue);
    let pins = model.terminal.marker_positions();
    assert_eq!(pins.len(), 2);
    let markers = json!([
        {"id": pins[0].0, "line": 0, "column": 0},
        {"id": pins[1].0, "line": 0, "column": 4}
    ]);

    let mut changed = Vec::with_capacity(SAMPLES);
    let mut duplicate = Vec::with_capacity(SAMPLES);
    let mut first = 0;
    let mut wire_bytes = 0;
    let mut trailers = [Value::Null, Value::Null];
    for i in 0..1 + WARMUP + SAMPLES {
        let enabled = i.is_multiple_of(2);
        let input = if enabled {
            b"\x1b[?2004h"
        } else {
            b"\x1b[?2004l"
        };
        for repeat in [false, true] {
            bytes.clear();
            let mut controls = (0, false);
            let start = Instant::now();
            let replies = model.feed(input, &queue);
            // Advance the queue deadline only. No desktop scheduling or painting.
            let now = Instant::now() + Duration::from_millis(16);
            let wake = queue.native_control(now, Focused, |control| {
                controls.0 += 1;
                controls.1 = matches!(control, NativeControl::Dirty);
                true
            });
            model.capture_at(&queue, false, now).unwrap();
            let chunk = queue.take_into(&mut bytes, usize::MAX, now);
            let ns = start.elapsed().as_nanos() as u64;

            assert!(replies.is_empty());
            assert_eq!((controls, wake), ((1, true), None));
            if repeat {
                assert!(chunk.is_none() && bytes.is_empty());
                if i > WARMUP {
                    duplicate.push(ns);
                }
            } else {
                let (offset, n) = chunk.unwrap();
                assert_eq!(n, bytes.len());
                assert_eq!(word(&bytes, 0), n);
                assert_eq!(&bytes[4..8], b"TVT\x01");
                assert_eq!(&bytes[28..38], &[0; 10]); // no glyphs, links or rows
                assert_eq!(word(&bytes, 42), n - 46);
                let state: Value = serde_json::from_slice(&bytes[46..]).unwrap();
                assert_eq!(
                    state["modes"].as_array().unwrap().contains(&json!(2004)),
                    enabled
                );
                assert_eq!(state["markers"], markers);
                assert_eq!(state["events"], json!([]));
                assert_eq!(state["search"]["pending"], false);
                assert_eq!(state["searchMatches"], json!([]));
                assert_eq!(state["selectionSeq"], 0);
                assert_eq!(state.get("selection"), Some(&Value::Null));
                if i < 2 {
                    trailers[i] = state;
                } else {
                    assert_eq!(state, trailers[i % 2]);
                }
                assert!(queue.acknowledge(offset + n as u64).unwrap());
                if i == 0 {
                    first = ns;
                } else if i > WARMUP {
                    changed.push(ns);
                    wire_bytes += n;
                }
            }
            quiet(&queue);
        }
    }

    let sent = quiet(&queue);
    let ticks = process_ticks();
    let idle = Instant::now();
    std::thread::sleep(Duration::from_secs(1));
    let idle_ns = idle.elapsed().as_nanos() as u64;
    let idle_ticks = process_ticks() - ticks;
    assert_eq!(quiet(&queue), sent);

    model
        .intent(NativeIntent::Search {
            query: "bcd".into(),
        })
        .unwrap();
    let (mut state, mut pending) = model.metadata().unwrap();
    for _ in 0..64 {
        if !pending {
            break;
        }
        (state, pending) = model.metadata().unwrap();
    }
    assert!(!pending);
    let value_control = (&state as &dyn std::any::Any).is::<Value>();
    let probe = serde_json::to_value(state).unwrap();
    assert_eq!(probe["search"]["totalMatches"], 1);
    let spans = probe["searchMatches"].as_array().unwrap();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0]["row"], 0);
    assert_eq!(spans[0]["startColumn"], 1);
    assert_eq!(spans[0]["endColumn"], 4);

    let stats = |samples: Vec<u64>| {
        assert_eq!(samples.len(), SAMPLES);
        let mut sorted = samples.clone();
        sorted.sort_unstable();
        json!({
            "n": SAMPLES,
            "median_ns": (sorted[SAMPLES / 2 - 1] + sorted[SAMPLES / 2]) as f64 / 2.0,
            "p95_ns": sorted[(95 * SAMPLES).div_ceil(100) - 1],
            "samples_ns": samples
        })
    };
    eprintln!(
        "NATIVE_PAIR {}",
        json!({
            "value_control": value_control, "probe": probe,
            "first_changed_ns": first, "warmup": WARMUP, "changed": stats(changed),
            "duplicate": stats(duplicate), "frames": SAMPLES, "bytes": wire_bytes,
            "duplicate_frames": 0, "idle_ns": idle_ns, "idle_process_ticks": idle_ticks,
            "idle_frames": 0, "trailers": trailers
        })
    );
}
