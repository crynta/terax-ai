use super::*;
use crate::Cell;

#[test]
fn captures_colors_wide_tails_clusters_and_clean_damage() {
    let mut terminal = Terminal::new(12, 3, 100).unwrap();
    terminal.write(b"\x1b[38;2;1;2;3;48;2;4;5;6;58;2;7;8;9;1;2;3;4;5;7;9;53m");
    terminal.write("界e\u{301}".as_bytes());
    terminal.write(b"\x1b[0m\x1b[3 q");
    let mut bridge = RenderBridge::new().unwrap();
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.damaged_rows, [0, 1, 2]);
    assert_eq!(
        frame.records[0],
        [0x79000001, 0x80060504, 0xff030201, 0xff090807]
    );
    assert_eq!(
        frame.records[1],
        [0x19000000, 0x80060504, 0xff030201, 0xff090807]
    );
    assert_eq!(&*frame.glyphs[0].codepoints, &[u32::from('界')]);
    assert_eq!(&*frame.glyphs[1].codepoints, &[u32::from('e'), 0x301]);
    assert_eq!(frame.glyphs[1].style, 3);
    assert_eq!(frame.blinking_cells, 2);
    assert_eq!(frame.cursor.col, 3);
    assert!(frame.cursor.blinking);
    assert_eq!(frame.cursor.style, 2);

    let frame = bridge.capture(&mut terminal).unwrap();
    assert!(frame.damaged_rows.is_empty());
    assert_eq!(frame.glyph_start, 2);
    assert_eq!(frame.blinking_cells, 2);

    terminal.write(b"!");
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.damaged_rows, [0]);
    assert_eq!(frame.glyph_start, 2);
    assert_eq!(&*frame.glyphs[2].codepoints, &[u32::from('!')]);
}

#[test]
fn sends_link_and_selection_damage_without_changed_gpu_words() {
    let mut terminal = Terminal::new(8, 3, 100).unwrap();
    terminal.write(b"abc");
    let mut bridge = RenderBridge::new().unwrap();
    let before = bridge.capture(&mut terminal).unwrap().records[..8].to_vec();

    terminal.write(b"\r\x1b]8;;https://example.com\x1b\\abc\x1b]8;;\x1b\\");
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.records[..8], before);
    assert_eq!(frame.damaged_rows, [0]);
    assert_eq!(frame.link_ids[..4], [1, 1, 1, 0]);
    assert_eq!(&*frame.links[0], b"https://example.com");

    terminal
        .select(Some((Cell { col: 1, row: 0 }, Cell { col: 2, row: 0 })))
        .unwrap();
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.damaged_rows, [0]);
    assert_eq!(frame.row_metadata[0].selection, Some((1, 2)));
    assert_eq!(frame.records[..8], before);

    terminal.select(None).unwrap();
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.damaged_rows, [0]);
    assert_eq!(frame.row_metadata[0].selection, None);
}

#[test]
fn overflow_starts_a_new_epoch_and_rebuilds_the_viewport() {
    let mut terminal = Terminal::new(8, 3, 100).unwrap();
    let mut bridge = RenderBridge::new().unwrap();
    terminal.write(b"a");
    let epoch = bridge.capture(&mut terminal).unwrap().epoch;

    bridge.glyphs.words = MAX_GLYPH_WORDS;
    terminal.write(b"b");
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.epoch, epoch.wrapping_add(1));
    assert!(frame.full_damage);
    assert!(frame.links_reset);
    assert_eq!(frame.glyph_start, 0);
    assert_eq!(frame.damaged_rows, [0, 1, 2]);
    assert_eq!(frame.records[0][0], 1);
    assert_eq!(frame.records[1][0], 2);
}

#[test]
fn refresh_restarts_the_stream_and_a_bridge_rejects_other_terminals() {
    let mut terminal = Terminal::new(8, 3, 100).unwrap();
    terminal.write(b"abc");
    let mut bridge = RenderBridge::new().unwrap();
    let epoch = bridge.capture(&mut terminal).unwrap().epoch;
    let mut another_terminal = Terminal::new(8, 3, 100).unwrap();
    assert!(bridge.capture(&mut another_terminal).is_err());

    bridge.request_full_refresh();
    let frame = bridge.capture(&mut terminal).unwrap();
    assert!(frame.full_damage);
    assert!(frame.links_reset);
    assert_eq!(frame.damaged_rows, [0, 1, 2]);
    assert_eq!(frame.epoch, epoch.wrapping_add(1));
    assert_eq!(frame.glyph_start, 0);
    assert_eq!(frame.glyphs.len(), 3);
}

#[test]
fn link_compaction_counts_only_growth_since_the_last_reset() {
    let retained = (MAX_LINK_BYTES + 1, MAX_LINKS + 1);
    let bytes = retained.0 + MAX_LINK_BYTES;
    let count = retained.1 + MAX_LINKS;
    assert!(!links_need_compaction(bytes, count, retained));
    assert!(links_need_compaction(bytes + 1, retained.1, retained));
    assert!(links_need_compaction(retained.0, count + 1, retained));
}

#[test]
fn compacting_the_link_table_resends_the_rows_the_receiver_cleared() {
    let mut terminal = Terminal::new(8, 3, 100).unwrap();
    terminal.write(b"\x1b]8;;https://example.com\x1b\\abc\x1b]8;;\x1b\\");
    let mut bridge = RenderBridge::new().unwrap();
    let frame = bridge.capture(&mut terminal).unwrap();
    assert_eq!(frame.link_ids[..4], [1, 1, 1, 0]);

    bridge.link_bytes = 1024 * 1024;
    let frame = bridge.capture(&mut terminal).unwrap();
    assert!(frame.links_reset);
    assert!(!frame.full_damage);
    assert_eq!(frame.damaged_rows, [0, 1, 2]);
    assert_eq!(frame.link_ids[..4], [1, 1, 1, 0]);

    let frame = bridge.capture(&mut terminal).unwrap();
    assert!(!frame.links_reset);
    assert!(frame.damaged_rows.is_empty());
}

#[test]
fn moves_the_cursor_without_dirty_rows() {
    let mut terminal = Terminal::new(8, 3, 100).unwrap();
    let mut bridge = RenderBridge::new().unwrap();
    bridge.capture(&mut terminal).unwrap();
    terminal.write(b"\x1b[2;3H");
    let frame = bridge.capture(&mut terminal).unwrap();
    assert!(frame.damaged_rows.is_empty());
    assert_eq!((frame.cursor.row, frame.cursor.col), (1, 2));
    assert!(frame.cursor.visible);
}
