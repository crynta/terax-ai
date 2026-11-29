use super::*;

#[test]
fn stop_skips_input_that_is_still_queued() {
    let (stop, cancel) = watch::channel(false);
    let (done, mut result) = oneshot::channel();
    let message = InputMessage {
        payload: InputPayload::Bytes(vec![b'\r']),
        cancel: Some(cancel),
        done: Some(done),
    };
    stop.send(true).unwrap();

    let mut received = Vec::new();
    message.deliver(
        &mut received,
        #[cfg(feature = "native-vt")]
        None,
    );
    assert!(received.is_empty());
    assert_eq!(result.try_recv().unwrap().unwrap_err(), "turn cancelled");
}

#[test]
fn stop_preserves_the_actual_outcome_of_a_started_write() {
    struct StopOnWrite(watch::Sender<bool>);

    impl Write for StopOnWrite {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.send_replace(true);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let (stop, cancel) = watch::channel(false);
    let (done, mut result) = oneshot::channel();
    InputMessage {
        payload: InputPayload::Bytes(b"prompt\r".to_vec()),
        cancel: Some(cancel),
        done: Some(done),
    }
    .deliver(
        &mut StopOnWrite(stop),
        #[cfg(feature = "native-vt")]
        None,
    );
    assert_eq!(result.try_recv().unwrap(), Ok(()));
}
