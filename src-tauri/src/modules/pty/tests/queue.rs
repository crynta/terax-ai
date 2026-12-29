use super::super::output::{MAX_IN_FLIGHT_BYTES, MAX_IN_FLIGHT_CHUNKS};
use super::super::wire::MAX_FRAME_PAYLOAD;
use super::*;
use std::sync::mpsc;
use std::thread;

fn take(queue: &OutputQueue) -> Option<Vec<u8>> {
    take_up_to(queue, usize::MAX)
}

fn take_up_to(queue: &OutputQueue, max: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    queue.take_into(&mut out, max, Instant::now())?;
    Some(out)
}

fn full_queue() -> Arc<OutputQueue> {
    let queue = Arc::new(OutputQueue::new(None));
    // 1 MiB in flight, 1 MiB pending: the 2 MiB bound is exactly full.
    assert!(queue.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    assert_eq!(take(&queue).unwrap().len(), MAX_IN_FLIGHT_BYTES);
    assert!(queue.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    queue
}

#[test]
fn an_overdraft_releases_a_reader_blocked_on_credit_without_any_acknowledgement() {
    let queue = full_queue();
    let (done, finished) = mpsc::channel();
    let reader = {
        let queue = queue.clone();
        thread::spawn(move || done.send(queue.push(&[7; 1000])).unwrap())
    };
    assert!(
        finished.recv_timeout(Duration::from_millis(100)).is_err(),
        "blocked while the queue is full"
    );
    queue.allow_overdraft(4096);
    assert_eq!(finished.recv_timeout(Duration::from_secs(5)), Ok(true));
    reader.join().unwrap();
    let summary = queue.summary();
    assert_eq!(summary.pending_len, MAX_IN_FLIGHT_BYTES + 1000);
    assert_eq!(summary.in_flight_bytes, MAX_IN_FLIGHT_BYTES);
}

#[test]
fn the_overdraft_is_a_bound_not_a_removal_of_backpressure() {
    let queue = full_queue();
    queue.allow_overdraft(100);
    assert!(queue.push(&[1; 100]));
    let (done, finished) = mpsc::channel();
    let reader = {
        let queue = queue.clone();
        thread::spawn(move || done.send(queue.push(&[2])).unwrap())
    };
    assert!(
        finished.recv_timeout(Duration::from_millis(100)).is_err(),
        "one byte past the overdraft waits again"
    );
    queue.close();
    assert_eq!(finished.recv_timeout(Duration::from_secs(5)), Ok(false));
    reader.join().unwrap();
}

#[test]
fn without_an_overdraft_the_usual_bound_holds() {
    let queue = full_queue();
    let (done, finished) = mpsc::channel();
    let reader = {
        let queue = queue.clone();
        thread::spawn(move || done.send(queue.push(&[1])).unwrap())
    };
    assert!(finished.recv_timeout(Duration::from_millis(100)).is_err());
    queue.close();
    assert_eq!(finished.recv_timeout(Duration::from_secs(5)), Ok(false));
    reader.join().unwrap();
}

#[test]
fn shell_exit_releases_a_blocked_reader_and_the_waiter_when_the_frontend_stops_acknowledging() {
    let queue = Arc::new(OutputQueue::new(None));
    // 1 MiB in flight, 1 MiB pending: the 2 MiB bound is exactly full.
    assert!(queue.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    assert_eq!(take(&queue).unwrap().len(), MAX_IN_FLIGHT_BYTES);
    assert!(queue.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    let (sent, received) = mpsc::channel();
    let reader = {
        let queue = queue.clone();
        let sent = sent.clone();
        thread::spawn(move || sent.send(!queue.push(&[1])).unwrap())
    };
    queue.set_exit_code(0);
    let waiter = {
        let queue = queue.clone();
        thread::spawn(move || {
            queue.wait_finished();
            sent.send(true).unwrap();
        })
    };
    queue.begin_exit(Duration::from_millis(30));
    // The reader gives up at the deadline; the waiter keeps the exit frame
    // pending for the hub to deliver, so it is not released by the timeout.
    assert!(received.recv_timeout(Duration::from_secs(1)).unwrap());
    reader.join().unwrap();
    assert!(received.recv_timeout(Duration::from_millis(50)).is_err());
    assert!(queue.summary().timed_out);
    assert!(queue.summary().exit_ready());
    assert_eq!(queue.summary().final_exit_code(), Some(-1));
    queue.mark_finished();
    assert!(received.recv_timeout(Duration::from_secs(1)).unwrap());
    waiter.join().unwrap();
}

#[test]
fn final_unacknowledged_chunk_times_out_after_reader_eof() {
    let queue = OutputQueue::new(None);
    queue.push(&[1]);
    take(&queue).unwrap();
    queue.finish_reading();
    queue.begin_exit(Duration::ZERO);
    assert!(matches!(
        queue.check_deadline(Instant::now()),
        Deadline::Expired
    ));
    assert!(queue.summary().timed_out);
    assert!(queue.is_closed());
    assert!(!queue.is_abandoned());
}

#[test]
fn progressing_exit_drain_preserves_tail_and_renews_deadline() {
    let queue = OutputQueue::new(None);
    queue.push(&[1]);
    take(&queue).unwrap();
    queue.begin_exit(Duration::from_secs(1));
    let stale = Instant::now();
    queue.arm_exit_deadline_at(stale, Duration::from_secs(1));
    queue.acknowledge(1).unwrap();
    assert!(queue.exit_deadline().unwrap() > Instant::now());
    queue.push(&[2]);
    assert_eq!(take(&queue).unwrap(), vec![2]);
    queue.finish_reading();
    queue.set_exit_code(0);
    assert!(!queue.summary().exit_ready());
    queue.acknowledge(2).unwrap();
    assert!(queue.summary().exit_ready());
    assert!(!queue.summary().timed_out);
    // An undelivered exit frame is still bounded by the deadline...
    assert!(matches!(
        queue.check_deadline(Instant::now()),
        Deadline::Armed(_)
    ));
    // ...and nothing is left to bound once it has been handed over.
    queue.mark_finished();
    assert!(matches!(
        queue.check_deadline(Instant::now() + Duration::from_secs(60)),
        Deadline::None
    ));
    assert!(!queue.summary().timed_out);
}

#[test]
fn reader_backpressure_releases_only_after_valid_cumulative_credit() {
    let queue = Arc::new(OutputQueue::new(None));
    assert!(queue.push(&vec![1; MAX_IN_FLIGHT_BYTES]));
    assert_eq!(take(&queue).unwrap().len(), MAX_IN_FLIGHT_BYTES);
    assert!(queue.push(&vec![1; MAX_IN_FLIGHT_BYTES]));
    let (sent, received) = mpsc::channel();
    let reader = {
        let queue = queue.clone();
        thread::spawn(move || sent.send(queue.push(&[2])).unwrap())
    };
    assert!(received.recv_timeout(Duration::from_millis(20)).is_err());
    assert!(queue.acknowledge(1).is_err());
    assert!(received.recv_timeout(Duration::from_millis(20)).is_err());
    queue.acknowledge(MAX_IN_FLIGHT_BYTES as u64).unwrap();
    assert!(received.recv_timeout(Duration::from_secs(1)).unwrap());
    reader.join().unwrap();
    assert_eq!(take(&queue).unwrap().len(), MAX_IN_FLIGHT_BYTES);
    queue.acknowledge(2 * MAX_IN_FLIGHT_BYTES as u64).unwrap();
    assert_eq!(take(&queue).unwrap(), vec![2]);
}

#[test]
fn eof_does_not_bypass_the_chunk_window_or_the_final_parser_acknowledgement() {
    let queue = OutputQueue::new(None);
    for byte in 0..MAX_IN_FLIGHT_CHUNKS as u8 {
        assert!(queue.push(&[byte]));
        assert_eq!(take(&queue).unwrap(), vec![byte]);
    }
    assert!(queue.push(&[200]));
    queue.finish_reading();
    queue.set_exit_code(0);
    // The window is full of tiny chunks: the tail must wait for credit.
    assert_eq!(take(&queue), None);
    assert!(!queue.summary().exit_ready());
    queue.acknowledge(2).unwrap();
    assert_eq!(take(&queue), Some(vec![200]));
    queue.acknowledge(2).unwrap();
    assert!(!queue.summary().exit_ready());
    queue.acknowledge(MAX_IN_FLIGHT_CHUNKS as u64 + 1).unwrap();
    assert!(queue.summary().exit_ready());
}

#[test]
fn close_releases_a_blocked_reader_and_waiter() {
    let queue = Arc::new(OutputQueue::new(None));
    assert!(queue.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    take(&queue).unwrap();
    assert!(queue.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    let (sent, received) = mpsc::channel();
    let reader = {
        let queue = queue.clone();
        let sent = sent.clone();
        thread::spawn(move || sent.send(!queue.push(&[1])).unwrap())
    };
    let waiter = {
        let queue = queue.clone();
        thread::spawn(move || {
            queue.wait_finished();
            sent.send(true).unwrap();
        })
    };
    assert!(received.recv_timeout(Duration::from_millis(30)).is_err());
    queue.close();
    assert!(received.recv_timeout(Duration::from_secs(1)).unwrap());
    assert!(received.recv_timeout(Duration::from_secs(1)).unwrap());
    reader.join().unwrap();
    waiter.join().unwrap();
    assert!(queue.is_abandoned());
    assert_eq!(queue.summary().pending_len, 0);
}

#[test]
fn take_respects_the_byte_window_and_frame_limit_and_keeps_order() {
    let queue = OutputQueue::new(None);
    let data: Vec<u8> = (0..255u8)
        .cycle()
        .take(3 * MAX_IN_FLIGHT_BYTES / 2)
        .collect();
    assert!(queue.push(&data[..MAX_IN_FLIGHT_BYTES]));
    assert!(queue.push(&data[MAX_IN_FLIGHT_BYTES..]));
    let mut out = Vec::new();
    let now = Instant::now();
    let (offset, n) = queue.take_into(&mut out, 1000, now).unwrap();
    assert_eq!((offset, n), (0, 1000));
    let (offset, n) = queue.take_into(&mut out, usize::MAX, now).unwrap();
    assert_eq!((offset, n), (1000, MAX_IN_FLIGHT_BYTES - 1000));
    assert_eq!(out, data[..MAX_IN_FLIGHT_BYTES]);
    // The window is full: the remaining half mebibyte waits for credit.
    assert_eq!(queue.take_into(&mut out, usize::MAX, now), None);
    assert_eq!(queue.summary().room, 0);
    assert_eq!(
        queue.summary().pending_len,
        data.len() - MAX_IN_FLIGHT_BYTES
    );
    queue.acknowledge(1000).unwrap();
    assert_eq!(
        queue.take_into(&mut out, usize::MAX, now),
        Some((MAX_IN_FLIGHT_BYTES as u64, 1000))
    );
    assert_eq!(
        out[MAX_IN_FLIGHT_BYTES..],
        data[MAX_IN_FLIGHT_BYTES..MAX_IN_FLIGHT_BYTES + 1000]
    );
}

#[test]
fn a_drained_flood_releases_its_buffer_instead_of_pinning_two_mebibytes() {
    let queue = OutputQueue::new(None);
    assert!(queue.push(&vec![9; MAX_IN_FLIGHT_BYTES]));
    assert!(queue.diagnostics().pending_capacity >= MAX_IN_FLIGHT_BYTES);
    assert_eq!(take(&queue).unwrap().len(), MAX_IN_FLIGHT_BYTES);
    assert_eq!(queue.diagnostics().pending_capacity, 0);
    assert!(queue.push(&[1, 2, 3]));
    assert!(queue.diagnostics().pending_capacity < RETAINED_CAPACITY);
}

#[test]
fn partial_takes_compact_instead_of_growing_without_bound() {
    let queue = OutputQueue::new(None);
    let mut expected = 0u64;
    let mut out = Vec::new();
    for round in 0..2000u32 {
        assert!(queue.push(&vec![round as u8; 100_000]));
        // Always leave a small remainder behind so the buffer never empties.
        let take = queue.summary().pending_len - 5_000;
        out.clear();
        let (offset, n) = queue.take_into(&mut out, take, Instant::now()).unwrap();
        assert_eq!(offset, expected);
        assert_eq!(n, take);
        expected += n as u64;
        queue.acknowledge(expected).unwrap();
        assert_eq!(queue.summary().pending_len, 5_000);
        assert!(queue.diagnostics().pending_capacity <= 4 * RETAINED_CAPACITY);
    }
}

#[test]
fn a_consumed_prefix_does_not_force_the_queue_to_grow() {
    let queue = OutputQueue::new(None);
    assert!(queue.push(&vec![1; MAX_IN_FLIGHT_BYTES]));
    let capacity = queue.diagnostics().pending_capacity;
    let mut out = Vec::new();
    let mut offset = 0;
    for _ in 0..32 {
        out.clear();
        let (start, count) = queue
            .take_into(&mut out, MAX_FRAME_PAYLOAD, Instant::now())
            .unwrap();
        assert_eq!(start, offset);
        offset += count as u64;
        queue.acknowledge(offset).unwrap();
        assert!(queue.push(&vec![2; count]));
        assert_eq!(queue.diagnostics().pending_capacity, capacity);
        assert_eq!(queue.summary().pending_len, MAX_IN_FLIGHT_BYTES);
    }
}

#[test]
fn partial_frames_reuse_the_consumed_prefix_before_growing() {
    let queue = OutputQueue::new(None);
    let half = MAX_IN_FLIGHT_BYTES / 2;
    let step = MAX_FRAME_PAYLOAD / 2;
    assert!(queue.push(&vec![1; half]));
    assert!(queue.push(&vec![2; half - step]));
    let capacity = queue.diagnostics().pending_capacity;
    let mut out = Vec::new();
    for size in [2 * step, step, step] {
        let (offset, n) = queue.take_into(&mut out, size, Instant::now()).unwrap();
        assert_eq!(n, size);
        queue.acknowledge(offset + n as u64).unwrap();
        assert!(queue.push(&vec![3; step]));
    }
    assert!(queue.push(&vec![4; 2 * step]));
    assert_eq!(queue.summary().pending_len, MAX_IN_FLIGHT_BYTES);
    assert_eq!(queue.diagnostics().pending_capacity, capacity);
}

#[test]
fn small_frames_reuse_the_ring_without_moving_the_backlog() {
    let queue = OutputQueue::new(None);
    let initial: Vec<u8> = (0..MAX_IN_FLIGHT_BYTES).map(|i| (i % 251) as u8).collect();
    assert!(queue.push(&initial));
    let capacity = queue.diagnostics().pending_capacity;
    let mut out = Vec::new();
    let mut consumed = 0;
    for size in [4096, 4096, 5001, 4096, 8192] {
        let start = queue.state.lock().unwrap().pending.as_slices().0.as_ptr();
        let (offset, n) = queue.take_into(&mut out, size, Instant::now()).unwrap();
        assert_eq!(offset, consumed as u64);
        queue.acknowledge(offset + n as u64).unwrap();
        assert!(queue.push(&initial[consumed..consumed + n]));
        consumed += n;
        let state = queue.state.lock().unwrap();
        assert_eq!(state.pending.capacity(), capacity);
        assert_eq!(state.pending.as_slices().0.as_ptr(), start.wrapping_add(n));
    }
    assert_eq!(out, initial[..consumed]);
    out.clear();
    let (_, n) = queue
        .take_into(&mut out, MAX_IN_FLIGHT_BYTES, Instant::now())
        .unwrap();
    assert_eq!(n, initial.len());
    assert_eq!(out[..n - consumed], initial[consumed..]);
    assert_eq!(out[n - consumed..], initial[..consumed]);
    assert_eq!(queue.diagnostics().pending_capacity, 0);
}

#[test]
fn closed_queues_refuse_new_work() {
    let queue = OutputQueue::new(None);
    queue.close();
    assert!(!queue.push(&[1]));
    assert_eq!(take(&queue), None);
    queue.close();
}

#[test]
fn delivery_failure_overrides_the_child_exit_status() {
    let queue = OutputQueue::new(None);
    queue.set_exit_code(7);
    assert_eq!(queue.summary().final_exit_code(), Some(7));
    queue.fail_reading();
    assert_eq!(queue.summary().final_exit_code(), Some(-1));
}

#[test]
fn only_the_first_bytes_and_the_immediate_threshold_poke_the_hub() {
    let wake = Arc::new(Wake::default());
    let queue = OutputQueue::new(Some(wake.clone()));
    let pokes = || {
        // A poke leaves `dirty` set; consuming it returns immediately.
        let start = Instant::now();
        wake.wait(Some(Duration::from_millis(15)));
        start.elapsed() < Duration::from_millis(10)
    };
    assert!(queue.push(&[1]));
    assert!(pokes());
    assert!(queue.push(&[2]));
    assert!(
        !pokes(),
        "bytes behind a pending queue must not wake the hub"
    );
    assert!(queue.push(&vec![3; IMMEDIATE_BYTES]));
    assert!(pokes(), "crossing 64 KiB makes the queue due immediately");
    assert!(queue.push(&[4; 100]));
    assert!(!pokes());
}

#[cfg(feature = "native-vt")]
#[test]
fn the_exit_deadline_releases_only_a_native_session_still_waiting_for_its_page() {
    for claimed in [false, true] {
        let queue = OutputQueue::new(None);
        queue.enable_native();
        assert!(queue.set_waiting_for_page(true));
        queue.finish_reading();
        queue.begin_exit(Duration::ZERO);
        queue.set_exit_code(0);
        if claimed {
            // The workspace accepted the claim but the hub has not yet rebound it.
            assert!(queue.set_waiting_for_page(false));
        }
        assert!(matches!(
            queue.check_deadline(Instant::now()),
            Deadline::Expired
        ));
        assert_eq!(queue.summary().finished, !claimed);
        assert_eq!(queue.summary().exit_ready(), claimed);
    }
}
