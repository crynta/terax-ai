use super::*;
use bytes::Bytes;
use futures_util::{future::Abortable, FutureExt};

#[test]
fn credit_is_counted_in_bytes_so_tiny_chunks_do_not_exhaust_the_window() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = &lease.control;
    // Hundreds of small SSE-sized chunks fit before any acknowledgment.
    for _ in 0..200 {
        assert_eq!(c.try_reserve(100), Ok(true));
    }
    assert_eq!(c.credit.lock().unwrap().outstanding(), 20_000);
}

#[test]
fn the_window_blocks_by_bytes_and_a_lone_packet_always_fits() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = &lease.control;
    assert_eq!(c.try_reserve(CHUNK_BYTES), Ok(true));
    assert_eq!(c.try_reserve(CHUNK_BYTES), Ok(true));
    assert_eq!(c.try_reserve(1), Ok(false), "128 KiB in flight");
    state
        .acknowledge("main", "request", CHUNK_BYTES as u64)
        .unwrap();
    assert_eq!(c.try_reserve(CHUNK_BYTES), Ok(true));
    assert_eq!(c.try_reserve(1), Ok(false));
}

#[test]
fn the_packet_ledger_is_bounded_even_for_one_byte_chunks() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = &lease.control;
    for _ in 0..MAX_UNACKED_PACKETS {
        assert_eq!(c.try_reserve(1), Ok(true));
    }
    assert_eq!(c.try_reserve(1), Ok(false));
    assert!(c.credit.lock().unwrap().boundaries.len() <= MAX_UNACKED_PACKETS);
    state
        .acknowledge("main", "request", (MAX_UNACKED_PACKETS / 2) as u64)
        .unwrap();
    assert_eq!(c.try_reserve(1), Ok(true));
}

#[test]
fn acknowledgments_must_land_on_unacknowledged_packet_boundaries() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = &lease.control;
    c.try_reserve(CHUNK_BYTES).unwrap();
    c.try_reserve(10).unwrap();
    assert!(state.acknowledge("main", "request", 1).is_err());
    assert!(
        state
            .acknowledge("main", "request", CHUNK_BYTES as u64 + 11)
            .is_err(),
        "credit that was never sent"
    );
    state
        .acknowledge("main", "request", CHUNK_BYTES as u64 + 10)
        .unwrap();
    state
        .acknowledge("main", "request", CHUNK_BYTES as u64)
        .unwrap();
    state
        .acknowledge("main", "request", CHUNK_BYTES as u64 + 10)
        .unwrap();
    assert_eq!(c.credit.lock().unwrap().outstanding(), 0);
    assert!(c.try_reserve(0).is_err());
    assert!(c.try_reserve(CHUNK_BYTES + 1).is_err());
}

#[tokio::test]
async fn reserve_resumes_when_credit_arrives() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = lease.control.clone();
    c.try_reserve(CHUNK_BYTES).unwrap();
    c.try_reserve(CHUNK_BYTES).unwrap();
    let mut waiting = std::pin::pin!({
        let c = c.clone();
        async move { c.reserve(10).await }
    });
    assert!(waiting.as_mut().now_or_never().is_none());
    state
        .acknowledge("main", "request", CHUNK_BYTES as u64)
        .unwrap();
    assert_eq!(waiting.as_mut().now_or_never(), Some(Ok(())));
}

#[tokio::test(start_paused = true)]
async fn a_consumer_that_grants_no_credit_is_abandoned_after_the_idle_timeout() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = lease.control.clone();
    c.try_reserve(CHUNK_BYTES).unwrap();
    c.try_reserve(CHUNK_BYTES).unwrap();
    let waiting = tokio::spawn({
        let c = c.clone();
        async move { c.reserve(CHUNK_BYTES).await }
    });
    tokio::time::sleep(CONSUMER_IDLE + Duration::from_secs(1)).await;
    let result = waiting.await.unwrap();
    assert!(result.unwrap_err().contains("stopped reading"));
}

#[tokio::test(start_paused = true)]
async fn steady_acknowledgments_keep_a_slow_consumer_alive() {
    let state = AiStreamState::default();
    let (lease, _) = state.start("main", "request").unwrap();
    let c = lease.control.clone();
    c.try_reserve(CHUNK_BYTES).unwrap();
    c.try_reserve(CHUNK_BYTES).unwrap();
    let waiting = tokio::spawn({
        let c = c.clone();
        async move { c.reserve(CHUNK_BYTES).await }
    });
    tokio::time::sleep(CONSUMER_IDLE - Duration::from_secs(1)).await;
    state
        .acknowledge("main", "request", CHUNK_BYTES as u64)
        .unwrap();
    assert_eq!(waiting.await.unwrap(), Ok(()));
}

#[test]
fn cancellation_is_owned_by_the_calling_window_and_releases_registration() {
    let state = AiStreamState::default();
    let (lease, registration) = state.start("main", "request").unwrap();
    state.cancel("settings", "request");
    assert!(!lease.control.abort.is_aborted());
    state.cancel("main", "request");
    assert!(Abortable::new(std::future::pending::<()>(), registration)
        .now_or_never()
        .unwrap()
        .is_err());
    drop(lease);
    assert_eq!(state.active(), 0);
}

#[tokio::test]
async fn closing_a_window_aborts_requests_waiting_for_consumer_credit() {
    let state = AiStreamState::default();
    let (lease, registration) = state.start("main", "request").unwrap();
    lease.control.try_reserve(CHUNK_BYTES).unwrap();
    lease.control.try_reserve(CHUNK_BYTES).unwrap();
    state.cancel_window("main");
    let control = lease.control.clone();
    assert!(Abortable::new(
        async move { control.reserve(CHUNK_BYTES).await },
        registration
    )
    .now_or_never()
    .is_none_or(|result| result.is_err()));
}

#[test]
fn registrations_are_bounded_and_ids_cannot_replace_live_owners() {
    let state = AiStreamState::default();
    let leases: Vec<_> = (0..MAX_REQUESTS)
        .map(|i| state.start("main", &i.to_string()).unwrap())
        .collect();
    assert!(state.start("main", "0").is_err());
    assert!(state.start("main", "overflow").is_err());
    drop(leases);
    assert!(state.start("main", "new").is_ok());
    assert!(state.start("main", "../invalid").is_err());
}

#[test]
fn packets_fill_to_the_chunk_limit_and_carry_the_remainder() {
    let mut packet = new_packet(1, 0);
    let mut carry = Bytes::from(vec![7u8; CHUNK_BYTES + 5]);
    fill_packet(&mut packet, &mut carry);
    assert_eq!(payload_len(&packet), CHUNK_BYTES);
    assert_eq!(carry.len(), 5);
    assert_eq!(packet[0], 1);

    let mut next = new_packet(1, 0);
    fill_packet(&mut next, &mut carry);
    assert_eq!(payload_len(&next), 5);
    assert!(carry.is_empty());

    let mut more = Bytes::from_static(b"abc");
    fill_packet(&mut next, &mut more);
    assert_eq!(
        payload_len(&next),
        8,
        "small chunks coalesce into one packet"
    );
    assert_eq!(&next[6..], b"abc");
}

#[test]
fn a_full_packet_takes_nothing_more() {
    let mut packet = new_packet(1, 0);
    let mut first = Bytes::from(vec![1u8; CHUNK_BYTES]);
    fill_packet(&mut packet, &mut first);
    let mut extra = Bytes::from_static(b"zz");
    fill_packet(&mut packet, &mut extra);
    assert_eq!(payload_len(&packet), CHUNK_BYTES);
    assert_eq!(extra.len(), 2);
}
