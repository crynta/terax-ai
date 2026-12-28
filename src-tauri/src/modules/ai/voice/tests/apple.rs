use super::*;

fn say(text: &str, closed: bool, last: bool) -> Option<Event> {
    Some(Event::Words {
        text: text.into(),
        closed,
        last,
    })
}

fn heard(events: Vec<Option<Event>>) -> Result<String, String> {
    let mut events = events.into_iter();
    listen(|_| events.next().flatten())
}

#[test]
fn words_before_a_pause_are_kept_when_the_recognizer_starts_again() {
    assert_eq!(
        heard(vec![
            say("How", false, false),
            say("How are you", false, false),
            say("Fine", false, false),
            say("Fine thanks", false, true),
        ])
        .unwrap(),
        "How are you Fine thanks"
    );
    assert_eq!(
        heard(vec![
            say("How are you?", true, false),
            say("Fine.", true, false),
            say("Fine.", false, true),
        ])
        .unwrap(),
        "How are you? Fine."
    );
}

#[test]
fn a_whole_final_text_is_not_written_twice() {
    assert_eq!(
        heard(vec![
            say("How are you", true, false),
            say("Fine", false, false),
            say("How are you? Fine.", false, true),
        ])
        .unwrap(),
        "How are you? Fine."
    );
    assert_eq!(
        heard(vec![
            say("Open the", false, false),
            say("Open a file", false, false),
            say("", false, true),
        ])
        .unwrap(),
        "Open a file"
    );
}

#[test]
fn a_missing_end_keeps_the_words_and_silence_is_no_failure() {
    assert_eq!(heard(vec![say("Go on", false, false)]).unwrap(), "Go on");
    let silence = |code| {
        Some(Event::Failed {
            code,
            text: "error".into(),
        })
    };
    assert_eq!(heard(vec![silence(NO_SPEECH)]).unwrap(), "");
    assert!(heard(vec![say("Go on", false, false), silence(203)]).is_err());
    assert!(heard(vec![]).is_err());
}

#[test]
fn only_the_persons_language_is_used() {
    let all = || {
        ["en-GB", "de-AT", "en-US", "de-DE", "en-AU", "zh-CN"]
            .map(String::from)
            .to_vec()
    };
    assert_eq!(candidates("en-AU", all()), ["en-AU", "en-US", "en-GB"]);
    assert_eq!(candidates("de-CH", all()), ["de-DE", "de-AT"]);
    assert_eq!(candidates("zh-Hans-CN", all()), ["zh-CN"]);
    assert!(candidates("nl-NL", all()).is_empty());
}

#[test]
fn a_recording_becomes_a_buffer() {
    let made = buffer(16_000, &[0, 16_384, -32_768]).unwrap();
    unsafe {
        assert_eq!(made.frameLength(), 3);
        let floats = std::slice::from_raw_parts((*made.floatChannelData()).as_ptr(), 3);
        assert_eq!(floats, [0.0, 0.5, -1.0]);
    }
}
