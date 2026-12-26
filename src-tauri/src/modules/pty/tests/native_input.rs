use super::*;
use terax_vt::Terminal;

#[test]
fn paste_submit_and_reports_use_live_modes() {
    let mut terminal = Terminal::new(40, 4, 0).unwrap();
    let focus = || NativeInput::Focus { focused: true };
    assert!(encode(focus(), &mut terminal).unwrap().is_empty());
    // An empty paste says that the clipboard holds something other than text.
    let empty = || NativeInput::Paste { text: "".into() };
    assert!(encode(empty(), &mut terminal).unwrap().is_empty());
    terminal.write(b"\x1b[?2004h\x1b[?1004h\x1b[?1002h\x1b[?1006h");
    assert_eq!(encode(focus(), &mut terminal).unwrap(), b"\x1b[I");
    assert_eq!(
        encode(empty(), &mut terminal).unwrap(),
        b"\x1b[200~\x1b[201~"
    );
    let text = "one\r\ntwo\x1b".to_string();
    assert_eq!(
        encode(NativeInput::Paste { text: text.clone() }, &mut terminal).unwrap(),
        "\x1b[200~one\rtwo␛\x1b[201~".as_bytes()
    );
    assert_eq!(
        encode(NativeInput::Submit { text }, &mut terminal).unwrap(),
        "\x1b[200~one\rtwo␛\x1b[201~\r".as_bytes()
    );
    assert_eq!(
        encode(NativeInput::Submit { text: "ls".into() }, &mut terminal).unwrap(),
        b"ls\r"
    );
    let mouse = || NativeInput::Mouse {
        button: 64,
        col: 3,
        row: 2,
        release: false,
        modifiers: 16,
        times: 2,
    };
    assert_eq!(
        encode(mouse(), &mut terminal).unwrap(),
        b"\x1b[<80;3;2M\x1b[<80;3;2M"
    );
    terminal.write(b"\x1b[?1002l");
    assert!(encode(mouse(), &mut terminal).unwrap().is_empty());
}

#[test]
fn kitty_press_and_release_follow_the_original_encoder_decision() {
    let mut term = Terminal::new(40, 4, 0).unwrap();
    let key = |key, action, mods, utf8: &str, base| NativeInput::Key {
        key,
        action,
        mods,
        utf8: Some(utf8.into()),
        unshifted_codepoint: Some(base),
        fallback: None,
    };
    term.write(b"\x1b[>3u");
    assert_eq!(encode(key(20, 1, 0, "a", 0), &mut term).unwrap(), b"a");
    assert!(encode(key(20, 0, 0, "a", 0), &mut term).unwrap().is_empty());
    assert_eq!(encode(key(78, 1, 0, "", 0), &mut term).unwrap(), b"\x1b[A");
    assert_eq!(
        encode(key(78, 0, 0, "", 0), &mut term).unwrap(),
        b"\x1b[1;1:3A"
    );
}

#[test]
fn conpty_mode_does_not_override_vt_input() {
    let mut terminal = Terminal::new(40, 4, 0).unwrap();
    terminal.write(b"\x1b[?9001h\x1b[?9001$p");
    assert!(terminal.mode(9001, false).unwrap());
    assert_eq!(terminal.take_replies(), b"\x1b[?9001;1$y");

    let enter = |mods| NativeInput::Key {
        key: 58,
        action: 1,
        mods,
        utf8: None,
        unshifted_codepoint: None,
        fallback: None,
    };
    assert_eq!(encode(enter(0), &mut terminal).unwrap(), b"\r");
    terminal.write(b"\x1b[>4;2m");
    assert_eq!(encode(enter(2), &mut terminal).unwrap(), b"\x1b[27;5;13~");
}
