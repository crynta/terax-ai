use super::*;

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
    queue.native_control(Instant::now(), |_| true);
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
    queue.native_control(Instant::now(), |control| {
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
    let wake = queue.native_control(until - Duration::from_millis(1), |control| {
        !matches!(control, crate::modules::pty::queue::NativeControl::Dirty)
    });
    assert_eq!(wake, Some(until));
    model.feed(b"\x1b[?2026l", &queue);
    model.capture(&queue, false).unwrap();
    assert!(queue.summary().pending_len > 0);
}
