use crate::{Cell, RenderBridge, Terminal, TerminalEvent};

#[test]
fn ui_modes_restore_primary_buffer_and_preserve_query_order() {
    let mut term = Terminal::new(80, 24, 1000).unwrap();
    term.write(b"shell$ ");
    // Typical tmux, vim and Neovim transitions: switch buffers, move the
    // cursor, select application keys, enable the mouse and push Kitty flags.
    term.write(b"\x1b[?1049h\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[>3u\x1b[Heditor\x1b[3;5H");
    assert!(term.alternate_screen().unwrap());
    assert_eq!(term.kitty_flags().unwrap(), 3);
    term.write(b"\x1b[6n\x1b[?6n\x1b[c\x1b[5n\x1b[>c");
    assert_eq!(
        term.take_replies(),
        b"\x1b[3;5R\x1b[?3;5;1R\x1b[?62;22;52c\x1b[0n\x1b[>1;10;0c"
    );
    term.write(b"\x1b[<u\x1b[?1006l\x1b[?1002l\x1b[?1l\x1b[?1049l");
    assert!(!term.alternate_screen().unwrap());
    assert_eq!(term.kitty_flags().unwrap(), 0);
    assert_eq!(
        term.text(Cell { col: 0, row: 0 }, Cell { col: 5, row: 0 })
            .unwrap(),
        b"shell$"
    );
}

#[test]
fn pixel_geometry_modes_and_termcap_replies() {
    let mut term = Terminal::new(80, 24, 1000).unwrap();
    term.set_pixel_size(720, 432).unwrap();
    term.write(
        b"\x1b[?2004$p\x1b[14t\x1b[16t\x1b[18t\x1b[?996n\x1bP+q544E;524742\x1b\\\x1bP$qm\x1b\\",
    );
    assert_eq!(term.take_replies(),b"\x1b[?2004;2$y\x1b[4;432;720t\x1b[6;18;9t\x1b[8;24;80t\x1b[?997;1n\x1bP1+r544E=787465726D2D67686F73747479\x1b\\\x1bP1+r524742=38\x1b\\\x1bP1$r0m\x1b\\");
}

#[test]
fn pruning_recycles_history_without_moving_active_cursor() {
    let mut term = Terminal::new(32, 4, 100).unwrap();
    for i in 0..3000 {
        term.write(format!("{i}\r\n").as_bytes());
    }
    term.set_scrollback_limits(0, 0).unwrap();
    term.write(b"ready\x1b[6n");
    assert_eq!(term.take_replies(), b"\x1b[4;6R");
    assert_eq!(term.scroll_position().unwrap(), (0, 0));
    assert_eq!(
        term.text(Cell { col: 0, row: 3 }, Cell { col: 4, row: 3 })
            .unwrap(),
        b"ready"
    );
}

#[test]
fn osc_scans_split_strings_and_ground_controls_without_printing_them() {
    let mut term = Terminal::new(120, 3, 100).unwrap();
    for split in [1, 7, 32, 66] {
        term.write(b"\x1bc");
        let mut input = b"before\x1b]2;".to_vec();
        input.extend_from_slice(&[b't'; 65]);
        input.extend_from_slice(b"\x1b\\\0\xc2\x9bafter\x07");
        for part in input.chunks(split) {
            term.write(part);
        }
        assert_eq!(
            term.text(Cell { col: 0, row: 0 }, Cell { col: 10, row: 0 })
                .unwrap(),
            b"beforeafter"
        );
        let (events, lost) = term.take_events();
        assert_eq!(lost, 0);
        assert!(events.contains(&TerminalEvent::Title(vec![b't'; 65])));
        assert!(events.contains(&TerminalEvent::Bell));
    }
}

#[test]
fn clipboard_delivers_complete_utf8_text_once_after_commit() {
    let mut term = Terminal::new(20, 2, 100).unwrap();
    let delivered = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = delivered.clone();
    term.set_clipboard_writer(move |text| {
        sink.lock().unwrap().push(text.to_owned());
        true
    });
    term.write(b"\x1b]52;c;aGVsbG8=\x07");
    term.write(b"\x1b]5522;type=write:id=42\x1b\\\x1b]5522;type=wdata:mime=dGV4dC9wbGFpbg==;SGVsbG8=\x1b\\");
    assert_eq!(*delivered.lock().unwrap(), ["hello"]);
    term.write(b"\x1b]5522;type=wdata\x1b\\");
    assert_eq!(*delivered.lock().unwrap(), ["hello", "Hello"]);
    assert_eq!(
        term.take_replies(),
        b"\x1b]5522;type=write:status=DONE:id=42\x1b\\"
    );
}

#[test]
fn markers_capture_the_parser_cursor_before_later_bytes_and_follow_reflow() {
    let mut term = Terminal::new(10, 3, 100).unwrap();
    term.enable_markers(true);
    term.write(b"\x1b]133;A\x07abcd\x1b]133;C\x07ef");
    let pins = term.marker_positions();
    assert_eq!(
        pins.iter().map(|p| p.1).collect::<Vec<_>>(),
        [Cell { row: 0, col: 0 }, Cell { row: 0, col: 4 }]
    );
    term.resize(3, 3).unwrap();
    assert_eq!(term.marker_positions()[1].1, Cell { row: 1, col: 1 });
    term.write(b"\x1bc");
    assert!(term.marker_positions().is_empty());
}

#[test]
fn hidden_parsing_next_full_frame_contains_only_the_latest_visible_content() {
    let mut term = Terminal::new(80, 20, 100).unwrap();
    for i in 0..150 {
        term.write(format!("line {i}\r\n").as_bytes());
    }
    let mut render = RenderBridge::new().unwrap();
    assert!(render.capture(&mut term).unwrap().full_damage);
    assert!(!render.capture(&mut term).unwrap().full_damage);
}

#[test]
fn block_capability_and_erase_keep_parser_order() {
    let script = b"\x1b]133;A\x07p\x1b]133;B;terax_blocks=0\x07x\x1b[2J\x1b]133;A\x07";
    for script in [
        script.to_vec(),
        script
            .iter()
            .flat_map(|b| {
                if *b == 7 {
                    b"\x1b\\".as_slice()
                } else {
                    std::slice::from_ref(b)
                }
            })
            .copied()
            .collect(),
    ] {
        for n in 1..script.len() + 1 {
            let mut t = Terminal::new(20, 4, 100).unwrap();
            t.enable_markers(true);
            for chunk in script.chunks(n) {
                t.write(chunk);
            }
            let events = t.take_events().0;
            assert!(
                matches!(
                    events[..],
                    [
                        TerminalEvent::SemanticPrompt { .. },
                        TerminalEvent::SemanticPrompt {
                            block_input: false,
                            ..
                        },
                        TerminalEvent::ScreenCleared,
                        TerminalEvent::SemanticPrompt { .. }
                    ]
                ),
                "{events:?}"
            );
            assert_eq!(t.marker_positions().len(), 1);
            t.write(b"\x1b[?1049h\x1b[2J\x1b[?1049l");
            assert_eq!(t.marker_positions().len(), 1);
        }
    }
}

#[path = "fixtures/editor_streams.rs"]
mod editor_streams;

#[test]
fn captured_editors_draw_file_and_restore_the_shell() {
    use editor_streams::*;
    for (name, start, exit, reply, tracks_mouse) in [
        (
            "vim",
            VIM_START,
            VIM_EXIT,
            b"\x1b[>1;10;0c".as_slice(),
            false,
        ),
        ("nvim", NVIM_START, NVIM_EXIT, b"\x1b[0n".as_slice(), true),
    ] {
        for chunk_size in [1, 63] {
            let mut term = Terminal::new(40, 8, 100).unwrap();
            term.write(b"shell$ ");
            for chunk in start.chunks(chunk_size) {
                term.write(chunk);
            }
            assert!(term.alternate_screen().unwrap(), "{name}");
            assert!(term.mode(1, false).unwrap(), "{name}");
            assert!(term.mode(2004, false).unwrap(), "{name}");
            assert_eq!(term.mode(1002, false).unwrap(), tracks_mouse, "{name}");
            assert!(
                term.take_replies()
                    .windows(reply.len())
                    .any(|bytes| bytes == reply),
                "{name}"
            );
            for (row, text) in [b"native vt fixture".as_slice(), b"editor body remains"]
                .iter()
                .enumerate()
            {
                assert_eq!(
                    term.text(
                        Cell {
                            row: row as u32,
                            col: 0
                        },
                        Cell {
                            row: row as u32,
                            col: (text.len() - 1) as u16
                        },
                    )
                    .unwrap(),
                    *text,
                    "{name}"
                );
            }
            for chunk in exit.chunks(chunk_size) {
                term.write(chunk);
            }
            assert!(!term.alternate_screen().unwrap(), "{name}");
            for mode in [1, 1002, 1004, 1006, 2004] {
                assert!(!term.mode(mode, false).unwrap(), "{name}: mode {mode}");
            }
            assert_eq!(term.scroll_position().unwrap(), (0, 0), "{name}");
            assert_eq!(
                term.text(Cell { row: 0, col: 0 }, Cell { row: 0, col: 5 })
                    .unwrap(),
                b"shell$",
                "{name}"
            );
        }
    }
}

#[test]
fn tmux_passthrough_query_and_cursor_match_the_adapted_model() {
    let mut terminal = Terminal::new(80, 24, 100).unwrap();
    let fixture = b"shell$ \x1bPtmux;\x1b\x1b]11;?\x07\x1b\\after\x1b[6n";
    for chunk in fixture.chunks(3) {
        terminal.write(chunk);
    }
    assert_eq!(
        terminal.take_replies(),
        b"\x1b]11;rgb:0000/0000/0000\x07\x1b[1;13R"
    );
}

#[test]
fn default_library_version_visibility_and_dynamic_color_queries_are_ordered() {
    let mut terminal = Terminal::new(80, 24, 100).unwrap();
    terminal
        .set_colors([205, 214, 244], [17, 17, 27], [249, 226, 175])
        .unwrap();
    terminal.write(b"\x1b[>q\x1b[?998n\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07");
    assert_eq!(terminal.take_replies(),b"\x1bP>|libghostty\x1b\\\x1b[?999;1n\x1b]10;rgb:cdcd/d6d6/f4f4\x07\x1b]11;rgb:1111/1111/1b1b\x07\x1b]12;rgb:f9f9/e2e2/afaf\x07");
}
