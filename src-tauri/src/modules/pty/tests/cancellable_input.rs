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

#[test]
fn short_writes_preserve_utf8_bytes_and_report_a_stalled_writer() {
    struct ShortWriter {
        bytes: Vec<u8>,
        limit: usize,
    }

    impl Write for ShortWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let n = bytes.len().min(2).min(self.limit - self.bytes.len());
            self.bytes.extend_from_slice(&bytes[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let input = "界e\u{301}\r".as_bytes();
    for limit in [2, input.len()] {
        let (done, mut result) = oneshot::channel();
        let mut writer = ShortWriter {
            bytes: Vec::new(),
            limit,
        };
        InputMessage {
            payload: InputPayload::Bytes(input.to_vec()),
            cancel: None,
            done: Some(done),
        }
        .deliver(
            &mut writer,
            #[cfg(feature = "native-vt")]
            None,
        );
        assert_eq!(writer.bytes, &input[..limit]);
        assert_eq!(result.try_recv().unwrap().is_ok(), limit == input.len());
    }
}

#[test]
fn large_input_is_written_in_order_in_bounded_chunks() {
    struct RecordingWriter(Vec<Vec<u8>>);

    impl Write for RecordingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let (done, mut result) = oneshot::channel();
    let mut bytes = vec![b'a'; MAX_WRITE_BYTES];
    bytes.extend(std::iter::repeat_n(b'b', MAX_WRITE_BYTES));
    bytes.push(b'\r');
    let mut writer = RecordingWriter(Vec::new());
    InputMessage {
        payload: InputPayload::Bytes(bytes.clone()),
        cancel: None,
        done: Some(done),
    }
    .deliver(
        &mut writer,
        #[cfg(feature = "native-vt")]
        None,
    );

    assert_eq!(result.try_recv().unwrap(), Ok(()));
    assert_eq!(
        writer.0.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        bytes.chunks(MAX_WRITE_BYTES).collect::<Vec<_>>(),
    );
}
