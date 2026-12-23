use super::*;
use crate::modules::pty::presentation::PresentationClass::Focused;

#[test]
fn selection_frames_keep_the_drag_anchor_and_copy_in_reading_order() {
    use super::super::{BufferPoint, BufferSelection};

    let point = |(line, column)| BufferPoint { line, column };
    for (anchor, focus, rectangular, expected) in [
        ((2, 3), (0, 1), false, "bcdefghijklmnop"),
        ((1, 3), (1, 1), false, "hij"),
        ((0, 3), (2, 1), true, "bcd\nhij\nnop"),
        ((2, 1), (0, 3), true, "bcd\nhij\nnop"),
        ((2, 3), (0, 1), true, "bcd\nhij\nnop"),
    ] {
        let mut model = NativeModel::new(6, 4, None, false).unwrap();
        model.terminal.write(b"abcdefghijklmnopqr");
        model
            .intent(NativeIntent::Selection {
                selection: Some(BufferSelection {
                    anchor: point(anchor),
                    focus: point(focus),
                    rectangular,
                }),
                seq: 2,
            })
            .unwrap();
        // An older clear may arrive between pointer input and the next frame.
        model
            .intent(NativeIntent::Selection {
                selection: None,
                seq: 1,
            })
            .unwrap();
        let (frame, _) = model.metadata().unwrap();
        assert_eq!(frame["selectionSeq"], 2);
        assert_eq!(
            frame["selection"],
            json!({
                "anchor": {"line": anchor.0, "column": anchor.1},
                "focus": {"line": focus.0, "column": focus.1},
                "rectangular": rectangular,
            })
        );
        let copied = model
            .intent(NativeIntent::Text {
                anchor: point(anchor),
                focus: point(focus),
                rectangular: Some(rectangular),
            })
            .unwrap();
        assert_eq!(copied.as_deref(), Some(expected));
    }
}

#[test]
fn semantic_events_survive_partial_delivery_and_retire_after_final_ack() {
    let mut model = NativeModel::new(12, 4, None, false).unwrap();
    let queue = OutputQueue::new(None);
    queue.enable_native();
    queue.set_native_visible(true, Instant::now());
    model.feed(b"\x1b]7;file:///tmp/work\x07", &queue);
    model.capture(&queue, false).unwrap();
    assert_eq!(model.events.len(), 1);
    let (first_end, _) = model.event_delivery.unwrap();
    queue.native_control(Instant::now(), Focused, |_| true);
    assert_eq!(
        queue.take_into(&mut Vec::new(), 17, Instant::now()),
        Some((0, 17))
    );
    queue.acknowledge(17).unwrap();

    // Simulate dropping the remaining response or hiding before it arrived.
    queue.set_native_visible(false, Instant::now());
    queue.set_native_visible(true, Instant::now());
    model.capture(&queue, false).unwrap();
    assert_eq!(model.event_start, 1);
    assert_eq!(model.events.len(), 1);
    let (end, count) = model.event_delivery.unwrap();
    assert_eq!(count, 1);
    assert!(end > first_end);
    let mut controls = Vec::new();
    queue.native_control(Instant::now(), Focused, |control| {
        controls.push(control);
        true
    });
    assert!(matches!(
        controls.as_slice(),
        [crate::modules::pty::queue::NativeControl::Reset(17)]
    ));
    let (offset, size) = queue
        .take_into(&mut Vec::new(), usize::MAX, Instant::now())
        .unwrap();
    assert_eq!(offset + size as u64, end);
    queue.acknowledge(end).unwrap();

    model.feed(b"\x07", &queue);
    assert_eq!(model.event_start, 2);
    assert_eq!(model.events.len(), 1);
    assert_eq!(model.events.front().unwrap().1["type"], "bell");
}

#[test]
fn synchronized_output_waits_for_release_or_one_second() {
    let mut model = NativeModel::new(12, 4, None, false).unwrap();
    let queue = OutputQueue::new(None);
    queue.enable_native();
    let start = Instant::now();
    queue.set_native_visible(true, start);
    model.feed(b"\x1b[?2026hheld", &queue);
    model.capture(&queue, false).unwrap();
    assert_eq!(queue.summary().pending_len, 0);
    let until = model.held_until.unwrap();
    assert!(until >= start + HOLD_TIMEOUT);
    let wake = queue.native_control(until - Duration::from_millis(1), Focused, |control| {
        !matches!(control, crate::modules::pty::queue::NativeControl::Dirty)
    });
    assert_eq!(wake, Some(until));
    model.feed(b"\x1b[?2026l", &queue);
    model.capture(&queue, false).unwrap();
    assert!(queue.summary().pending_len > 0);
}

#[test]
fn identical_updates_send_no_native_frame_but_rows_cursor_modes_and_events_still_deliver() {
    let mut model = NativeModel::new(12, 4, None, false).unwrap();
    let queue = OutputQueue::new(None);
    queue.enable_native();
    queue.set_native_visible(true, Instant::now());
    let take = |model: &mut NativeModel, input: &[u8]| {
        model.feed(input, &queue);
        let now = Instant::now() + Duration::from_millis(16);
        queue.native_control(now, Focused, |_| true);
        model.capture_at(&queue, false, now).unwrap();
        let mut bytes = Vec::new();
        if let Some((offset, count)) = queue.take_into(&mut bytes, usize::MAX, now) {
            queue.acknowledge(offset + count as u64).unwrap();
        }
        bytes
    };
    assert!(!take(&mut model, b"A\r").is_empty());
    let identical_bytes: usize = (0..64).map(|_| take(&mut model, b"A\r").len()).sum();
    assert_eq!(identical_bytes, 0);

    // Both glyphs are already in the dictionary. Replacing the row while
    // restoring the cursor only needs one binary row, with no JSON trailer.
    let changed = take(&mut model, b"B\r");
    assert_eq!(changed.len(), 42 + 16 + 10 + 12 * 16);
    let reused_glyph = take(&mut model, b"A\r");
    assert_eq!(reused_glyph.len(), 42 + 10 + 12 * 16);
    assert_eq!(
        u16::from_le_bytes(reused_glyph[36..38].try_into().unwrap()),
        1
    );

    let cursor = take(&mut model, b"\x1b[4 q");
    assert_eq!(cursor.len(), 42, "cursor-only change has no row damage");
    let mode = take(&mut model, b"\x1b[?2004h");
    assert_eq!(u16::from_le_bytes(mode[36..38].try_into().unwrap()), 0);
    let metadata: Value = serde_json::from_slice(&mode[46..]).unwrap();
    assert!(metadata["modes"].as_array().unwrap().contains(&json!(2004)));

    let bell = take(&mut model, b"\x07");
    let metadata: Value = serde_json::from_slice(&bell[46..]).unwrap();
    assert_eq!(metadata["events"][0]["type"], "bell");
    assert!(
        take(&mut model, b"\x00").is_empty(),
        "ACK alone has no damage"
    );
}

fn picture(width: u32, height: u32) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let size = (width * height * 4) as usize;
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&vec![83; size])
        .unwrap();
    format!(
        "\x07\x1b_Ga=T,i=7,f=100,c=20,r=8;{}\x1b\\",
        STANDARD.encode(png)
    )
}

fn start_picture(command: &str) -> (NativeModel, OutputQueue) {
    let mut model = NativeModel::new(80, 24, None, false).unwrap();
    model.resize(80, 24, 800, 480).unwrap();
    let queue = OutputQueue::new(None);
    queue.enable_native();
    queue.set_native_visible(true, Instant::now());
    let reply = model.feed(command.as_bytes(), &queue);
    assert!(
        reply.ends_with(b";OK\x1b\\"),
        "{}",
        String::from_utf8_lossy(&reply)
    );
    model.capture(&queue, false).unwrap();
    (model, queue)
}

#[test]
fn large_picture_stages_one_window_and_retires_events_only_after_pixels() {
    use crate::modules::pty::output::MAX_IN_FLIGHT_BYTES;
    let (mut model, queue) = start_picture(&picture(2660, 1520));
    let size = 2660 * 1520 * 4;
    let start = Instant::now();
    let mut peak = 0;
    let mut seen = 0;
    let mut parts = 0;
    loop {
        queue.native_control(Instant::now(), Focused, |_| true);
        let state = queue.summary();
        peak = peak.max(state.pending_len + state.in_flight_bytes);
        assert!(peak <= MAX_IN_FLIGHT_BYTES);
        let mut bytes = Vec::new();
        let Some((offset, n)) = queue.take_into(&mut bytes, usize::MAX, Instant::now()) else {
            break;
        };
        if offset == 0 {
            assert_eq!(
                u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize,
                n
            );
            assert_eq!(model.event_delivery.unwrap().0, (n + size) as u64);
        } else {
            assert!(bytes.iter().all(|&b| b == 83));
            seen += n;
            parts += 1;
        }
        queue.acknowledge(offset + n as u64).unwrap();
        model.capture(&queue, false).unwrap();
        assert_eq!(model.events.len(), usize::from(seen < size));
    }
    assert_eq!(seen, size);
    println!(
        "2660x1520, {parts} stages, peak pending+flight {peak} bytes, including byte checks {:?}",
        start.elapsed()
    );
}

#[test]
fn slow_panes_cannot_accumulate_uploads_and_stale_pixels_are_discarded() {
    use crate::modules::pty::{
        output::{MAX_BUFFERED_BYTES, MAX_IN_FLIGHT_BYTES},
        queue::NativeControl,
    };
    let command = picture(800, 800);
    let mut panes = [start_picture(&command), start_picture(&command)];
    for (model, queue) in &mut panes {
        let now = Instant::now();
        queue.native_control(now, Focused, |_| true);
        let mut bytes = Vec::new();
        let (_, n) = queue.take_into(&mut bytes, usize::MAX, now).unwrap();
        queue.acknowledge(n as u64).unwrap();
        model.capture(queue, false).unwrap();
        let (_, n) = queue.take_into(&mut bytes, usize::MAX, now).unwrap();
        assert_eq!(n, MAX_IN_FLIGHT_BYTES);
        for _ in 0..4 {
            model.capture(queue, false).unwrap();
        }
        let state = queue.summary();
        assert_eq!(
            state.pending_len + state.in_flight_bytes,
            MAX_BUFFERED_BYTES
        );
        assert!(queue.take_into(&mut bytes, 1, now).is_none());
    }
    let [(model, queue), (_, hidden)] = &mut panes;
    hidden.set_native_visible(false, Instant::now());
    assert_eq!(hidden.summary().pending_len, 0);
    assert_eq!(hidden.summary().in_flight_bytes, 0);
    queue.acknowledge(queue.summary().sent).unwrap();
    let mut bytes = Vec::new();
    queue
        .take_into(&mut bytes, usize::MAX, Instant::now())
        .unwrap();
    model.feed(b"\x1b_Ga=T,i=7,s=1,v=1,f=24;AAAA\x1b\\", queue);
    model.capture(queue, false).unwrap();
    assert_eq!(queue.summary().pending_len, 0);
    let mut reset = false;
    queue.native_control(Instant::now(), Focused, |control| {
        reset |= matches!(control, NativeControl::Reset(_));
        true
    });
    assert!(reset);
    model.capture(queue, false).unwrap();
    assert_eq!(model.uploads.remaining(), 3);
    assert_eq!(model.events.len(), 1);
}
