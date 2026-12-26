use super::*;
use crate::modules::pty::presentation::PresentationClass::Focused;
use terax_vt::frame::RenderFrame;

fn glyph_at<'a>(frame: &'a RenderFrame<'_>, index: usize) -> &'a [u32] {
    const GLYPH_ID_MASK: u32 = 0x00ff_ffff;
    let id = (frame.records[index][0] & GLYPH_ID_MASK) as usize;
    assert_ne!(id, 0, "missing glyph at cell {index}");
    &frame.glyphs[id - 1].codepoints
}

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
fn resize_reflows_wide_and_combining_text_without_changing_copy_or_losing_replies() {
    use super::super::BufferPoint;

    const WIDE_LEAD: u32 = 1 << 30;
    let mut model = NativeModel::new(6, 3, None, false).unwrap();
    let queue = OutputQueue::new(None);
    queue.enable_native();
    let text = "abcde界e\u{301}";
    for chunk in text.as_bytes().chunks(3) {
        assert!(model.feed(chunk, &queue).is_empty());
    }
    let selection = |line, column| NativeIntent::Text {
        anchor: BufferPoint { line, column },
        focus: BufferPoint { line: 0, column: 0 },
        rectangular: Some(false),
    };
    for (cols, line, column, reply) in [
        (6, 1, 2, b"\x1b[2;4R"),
        (12, 0, 7, b"\x1b[1;9R"),
        (6, 1, 2, b"\x1b[2;4R"),
    ] {
        model.resize(cols, 3, 0, 0).unwrap();
        let frame = model.render.capture(&mut model.terminal).unwrap();
        assert_eq!((frame.cols, frame.rows), (cols, 3));
        assert!(frame.full_damage);
        assert_eq!(frame.row_metadata[0].spacer_head, line == 1);
        assert_eq!(frame.row_metadata[1].wrapped, line == 1);
        let lead = if line == 1 { usize::from(cols) } else { 5 };
        assert_ne!(frame.records[lead][0] & WIDE_LEAD, 0);
        assert_eq!(glyph_at(&frame, lead), [u32::from('界')]);
        assert_eq!(frame.records[lead + 1][0], 0);
        assert_eq!(glyph_at(&frame, lead + 2), [u32::from('e'), 0x301]);
        assert_eq!(u32::from(frame.cursor.row), line);
        assert_eq!(frame.cursor.col, column + 1);
        let copied = model.intent(selection(line, column)).unwrap();
        assert_eq!(copied.as_deref(), Some(text));
        if line == 1 {
            let first_row = model.intent(selection(0, cols - 1)).unwrap();
            assert_eq!(first_row.as_deref(), Some("abcde界"));
        }
        assert!(model.feed(b"\x1b[6", &queue).is_empty());
        assert_eq!(model.feed(b"n", &queue), reply);
    }
}

#[test]
fn scrollback_clamps_to_both_ends_and_pruning_preserves_the_live_rows() {
    let mut model = NativeModel::new(120, 3, None, false).unwrap();
    model.intent(NativeIntent::Scrollback { lines: 2 }).unwrap();
    model.terminal.write(b"0\r\n1\r\n2\r\n3\r\n4");
    for (offset, expected, digits) in [(u32::MAX, 2, "012"), (0, 0, "234")] {
        model.intent(NativeIntent::ScrollTo { offset }).unwrap();
        assert_eq!(model.terminal.scroll_position().unwrap(), (expected, 2));
        let frame = model.render.capture(&mut model.terminal).unwrap();
        for (row, digit) in digits.chars().enumerate() {
            assert_eq!(
                glyph_at(&frame, row * usize::from(frame.cols)),
                [u32::from(digit)]
            );
        }
    }

    // Ghostty reclaims whole pages, so the exact retained count depends on the page layout.
    model.terminal.write(b"\r\n5");
    model.terminal.write(&b"\r\nx".repeat(512));
    model.terminal.write(b"\r\na\r\nb\r\nc");
    let history = model.terminal.scrollback_rows().unwrap();
    assert!((1..512).contains(&history), "retained {history} rows");
    let tail = || NativeIntent::Tail { lines: 3 };
    assert_eq!(model.intent(tail()).unwrap().as_deref(), Some("a\nb\nc"));
    model.terminal.write(b"\x1b[3J");
    assert_eq!(model.terminal.scroll_position().unwrap(), (0, 0));
    assert_eq!(model.intent(tail()).unwrap().as_deref(), Some("a\nb\nc"));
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
