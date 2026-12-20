use crate::modules::pty::{
    hub::{Command, Endpoint, HubCore, Reply, STATUS_OK},
    native::{NativeIntent, NativeModel},
    output::MAX_IN_FLIGHT_BYTES,
    presentation::{PresentationClass, IMMEDIATE_BYTES, INTERACTIVE_COALESCE, SUSTAINED_WINDOW},
    queue::OutputQueue,
    wire::{decode_frames, Ack, Frame, StreamRequest, MAX_FRAME_PAYLOAD},
};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

struct Capture(mpsc::Sender<Vec<u8>>);

impl Reply for Capture {
    fn send(self: Box<Self>, status: u16, body: Vec<u8>) {
        assert_eq!(status, STATUS_OK);
        self.0.send(body).unwrap();
    }
}

const IDS: [u32; 10] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

fn native_delivery(focus: &[u32]) -> Vec<u32> {
    let mut hub = HubCore::new(Box::new(|| Ok(1)), Arc::default(), Arc::default());
    let label: Arc<str> = Arc::from("main");
    let start = Instant::now();
    hub.apply(
        Command::OpenStream {
            label: label.clone(),
            reply: Box::new(|token| assert_eq!(token, Ok(1))),
        },
        start,
    );
    let mut panes = IDS.map(|id| {
        let queue = Arc::new(OutputQueue::new(None));
        queue.enable_native();
        hub.apply(
            Command::Register {
                id,
                label: label.clone(),
                queue: queue.clone(),
                class: PresentationClass::Hidden,
            },
            start,
        );
        (id, queue, NativeModel::new(32, 4, None, false).unwrap())
    });
    let (tx, rx) = mpsc::channel();
    let poll = |hub: &mut HubCore, acks, now| {
        hub.apply(
            Command::Request {
                label: label.clone(),
                endpoint: Endpoint::Poll,
                request: StreamRequest { token: 1, acks },
                reply: Box::new(Capture(tx.clone())),
            },
            now,
        );
        hub.step(now)
    };
    poll(&mut hub, IDS.map(|id| Ack { id, bytes: 0 }).into(), start);
    assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));

    // Both runs start with the same ten attached hidden queues.
    hub.apply(
        Command::SetPresentation {
            label: label.clone(),
            ids: focus.to_vec(),
            class: PresentationClass::Focused,
            seq: 1,
        },
        start,
    );
    for (id, queue, model) in &mut panes {
        let text = format!("pty-{id}");
        model.feed(text.as_bytes(), queue);
        let tail = model.intent(NativeIntent::Tail { lines: 4 }).unwrap();
        assert_eq!(tail.as_deref(), Some(text.as_str()));
    }
    hub.step(Instant::now());
    let notices = rx.try_recv().unwrap();
    for (_, queue, model) in &mut panes {
        model.capture(queue, false).unwrap();
    }
    let sent = Instant::now();
    poll(&mut hub, Vec::new(), sent);
    let body = rx.try_recv().unwrap();
    let mut delivered = Vec::new();
    let mut acks = Vec::new();
    for frame in decode_frames(&body).unwrap() {
        let Frame::Native {
            id,
            offset: 0,
            payload,
        } = frame
        else {
            panic!("expected an initial native payload");
        };
        assert_eq!(&payload[4..7], b"TVT");
        delivered.push(id);
        acks.push(Ack {
            id,
            bytes: payload.len() as u64,
        });
    }
    let expected: Vec<_> = delivered
        .iter()
        .flat_map(|&id| {
            [
                Frame::NativeReset { id, offset: 0 },
                Frame::NativeDirty { id },
            ]
        })
        .collect();
    assert_eq!(decode_frames(&notices).unwrap(), expected);

    // A visible but unfocused pane would miss the interactive deadline.
    let burst = sent + SUSTAINED_WINDOW + Duration::from_millis(1);
    for (_, queue, _) in &panes {
        queue.dirty_native_output(burst, IMMEDIATE_BYTES - 1);
    }
    let due = burst + INTERACTIVE_COALESCE;
    assert_eq!(poll(&mut hub, acks, burst), Some(due));
    assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    hub.step(due);
    let dirty: Vec<_> = delivered
        .iter()
        .map(|&id| Frame::NativeDirty { id })
        .collect();
    assert_eq!(decode_frames(&rx.try_recv().unwrap()).unwrap(), dirty);

    for (_, queue, _) in &panes {
        if let Some(ticket) = queue.begin_native_capture(false, due) {
            queue.commit_native(ticket, Vec::new(), due).unwrap();
        }
        queue.dirty_native_output(due, IMMEDIATE_BYTES);
    }
    poll(&mut hub, Vec::new(), due);
    assert_eq!(decode_frames(&rx.try_recv().unwrap()).unwrap(), dirty);
    delivered
}

#[test]
fn native_delivery_distinguishes_one_focused_pane_from_ten_after_attachment() {
    assert_eq!(native_delivery(&[7]), [7]);
    assert_eq!(native_delivery(&IDS), IDS);
}

#[test]
fn a_resized_native_frame_waits_for_credit_and_resumes_at_the_next_byte() {
    let queue = OutputQueue::new(None);
    queue.enable_native();
    let now = Instant::now();
    queue.set_native_visible(true, now);
    queue.native_control(now, PresentationClass::Focused, |_| true);
    let mut model = NativeModel::new(100, 30, None, false).unwrap();
    model.capture(&queue, false).unwrap();
    let (_, first) = queue
        .take_into(&mut Vec::new(), MAX_FRAME_PAYLOAD, Instant::now())
        .unwrap();
    let start = first as u64;
    assert_eq!(queue.acknowledge(start), Ok(true));

    // The full grid alone exceeds one credit window.
    model.resize(256, 257, 0, 0).unwrap();
    model.dirty(&queue, Instant::now());
    model.capture(&queue, false).unwrap();
    let mut bytes = Vec::new();
    let now = Instant::now();
    while let Some((offset, count)) = queue.take_into(&mut bytes, MAX_FRAME_PAYLOAD, now) {
        assert_eq!(offset, start + (bytes.len() - count) as u64);
    }
    assert_eq!(bytes.len(), MAX_IN_FLIGHT_BYTES);
    assert_eq!(u16::from_le_bytes(bytes[10..12].try_into().unwrap()), 256);
    assert_eq!(u16::from_le_bytes(bytes[12..14].try_into().unwrap()), 257);
    let remaining = queue.summary().pending_len;
    assert!(remaining > 0);
    assert_eq!(queue.acknowledge(start), Ok(false));
    assert!(queue
        .take_into(&mut bytes, MAX_FRAME_PAYLOAD, now)
        .is_none());
    assert_eq!(
        queue.acknowledge(start + MAX_FRAME_PAYLOAD as u64),
        Ok(true)
    );
    assert_eq!(
        queue.take_into(&mut bytes, MAX_FRAME_PAYLOAD, now),
        Some((start + MAX_IN_FLIGHT_BYTES as u64, remaining))
    );
    assert_eq!(
        u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize,
        bytes.len()
    );
    assert_eq!(queue.acknowledge(start + bytes.len() as u64), Ok(true));
    assert_eq!(queue.summary().in_flight_bytes, 0);
}
