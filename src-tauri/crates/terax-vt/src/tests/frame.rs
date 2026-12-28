use super::*;
use crate::{RenderBridge, Terminal};

#[test]
fn encodes_row_bytes_and_only_new_table_entries() {
    let mut terminal = Terminal::new(3, 2, 100).unwrap();
    let mut bridge = RenderBridge::new().unwrap();
    terminal.write(b"A");
    let mut encoded = Vec::new();
    let frame = bridge.capture(&mut terminal).unwrap();
    frame.encode(&mut encoded).unwrap();

    let packed_a = frame.records[0];
    let rgba_words: Vec<_> = packed_a
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    assert_eq!(encoded.len(), 42 + 16 + 2 * (48 + 10));
    assert_eq!(&encoded[..4], &(encoded.len() as u32).to_le_bytes());
    assert_eq!(&encoded[4..8], b"TVT\x01");
    assert_eq!(&encoded[8..14], &[3, 0, 3, 0, 2, 0]);
    assert_eq!(&encoded[28..38], &[1, 0, 0, 0, 0, 0, 0, 0, 2, 0]);
    assert_eq!(
        &encoded[42..58],
        &[1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, b'A', 0, 0, 0]
    );
    assert_eq!(&encoded[66..82], &rgba_words);

    terminal.write(b"B");
    let frame = bridge.capture(&mut terminal).unwrap();
    frame.encode(&mut encoded).unwrap();
    assert_eq!(encoded.len(), 42 + 16 + 48 + 10);
    assert_eq!(&encoded[28..38], &[1, 0, 0, 0, 0, 0, 0, 0, 1, 0]);
    assert_eq!(
        &encoded[42..58],
        &[2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, b'B', 0, 0, 0]
    );

    let frame = bridge.capture(&mut terminal).unwrap();
    frame.encode(&mut encoded).unwrap();
    assert_eq!(encoded.len(), 42);
    assert_eq!(&encoded[28..38], &[0; 10]);
}

#[test]
fn distinguishes_wide_wrap_padding_from_a_typed_space() {
    for (text, spacer) in [("abc界", true), ("abc 界", false)] {
        let mut terminal = Terminal::new(4, 2, 100).unwrap();
        terminal.write(text.as_bytes());
        let mut bridge = RenderBridge::new().unwrap();
        let frame = bridge.capture(&mut terminal).unwrap();
        assert_eq!(frame.row_metadata[0].spacer_head, spacer);
        assert!(frame.row_metadata[1].wrapped);
        let mut encoded = Vec::new();
        frame.encode(&mut encoded).unwrap();
        // Two four-column rows without hyperlinks end this packet.
        let extra = if spacer { 0 } else { 4 };
        let first = encoded.len() - 2 * (10 + 4 * 16) - extra;
        assert_eq!(encoded[first + 2] & 4 != 0, spacer);
        assert_eq!(encoded[first + 2] & 8 == 0, spacer);
        assert_eq!(frame.records[3][0], 0);
        if !spacer {
            let bounds = first + 10 + 4 * 16;
            assert_eq!(&encoded[bounds..bounds + 4], &[3, 0, 4, 0]);
        }
    }
}

#[test]
fn erasing_a_typed_space_updates_the_cached_text_without_interning_a_glyph() {
    let mut terminal = Terminal::new(4, 2, 100).unwrap();
    let mut bridge = RenderBridge::new().unwrap();
    terminal.write(b" \x1b[2C ");
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.row_metadata[0].spaces, Some((0, 4)));
    assert_eq!(frame.records[0], frame.records[1]);
    assert_eq!(frame.records[0], frame.records[3]);
    assert!(frame.glyphs.is_empty());
    let mut encoded = Vec::new();
    frame.encode(&mut encoded).unwrap();
    assert_eq!(&encoded[4..8], b"TVT\x02");
    assert_eq!(encoded.len(), 42 + 2 * (10 + 4 * 16) + 4);

    terminal.write(b"\r\x1b[2K");
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.damaged_rows, [0]);
    assert_eq!(frame.records[0][0], 0);
    assert_eq!(frame.row_metadata[0].spaces, None);
    frame.encode(&mut encoded).unwrap();
    assert_eq!(&encoded[4..8], b"TVT\x01");
}

#[test]
fn splits_large_logical_frame_without_losing_bytes_or_epoch() {
    let mut terminal = Terminal::new(160, 80, 100).unwrap();
    let mut bridge = RenderBridge::new().unwrap();
    let frame = bridge.capture(&mut terminal).unwrap();
    let mut encoded = Vec::new();
    frame.encode(&mut encoded).unwrap();
    assert!(encoded.len() > 3 * PTY_CHUNK_BYTES);
    let chunks: Vec<_> = pty_chunks(&encoded).collect();
    assert_eq!(chunks[0].len(), PTY_CHUNK_BYTES);
    assert_eq!(chunks[1].len(), PTY_CHUNK_BYTES);
    assert_eq!(chunks.concat(), encoded);
    assert_eq!(&chunks[0][14..18], &frame.epoch.to_le_bytes());
}
