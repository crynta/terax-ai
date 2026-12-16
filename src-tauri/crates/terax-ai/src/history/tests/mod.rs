use serde_json::{Value, json};

use super::{Conversation, DecodeError, Format, derive_title, has_current_prefix};

#[test]
fn round_trips_ui_message_parts_and_provider_metadata() {
    let bytes = include_bytes!("ui-messages.json");
    let original: Value = serde_json::from_slice(bytes).unwrap();
    let (conversation, format) = Conversation::decode(bytes).unwrap();
    assert_eq!(format, Format::UiMessages);
    assert_eq!(
        serde_json::to_value(&conversation.messages).unwrap(),
        original
    );
    let encoded = conversation.encode().unwrap();
    assert!(has_current_prefix(&encoded));
    assert_eq!(
        Conversation::decode(&encoded).unwrap(),
        (conversation, Format::Versioned)
    );
}

#[test]
fn detects_a_future_version_before_requiring_messages() {
    assert!(matches!(
        Conversation::decode(br#"{"version":3,"events":[]}"#),
        Err(DecodeError::Version(3))
    ));
}

#[test]
fn titles_skip_attachments_and_inline_context_and_keep_the_first_user_line() {
    let (conversation, _) = Conversation::decode(include_bytes!("ui-messages.json")).unwrap();
    assert_eq!(
        derive_title(&conversation.messages),
        "Why does opening Settings reset my selec…"
    );
    assert_eq!(
        derive_title(&[json!({
            "role": "user",
            "parts": [
                {"type": "file", "url": "data:image/png;base64,aa"},
                {"type": "text", "text": "<terminal-context>x</terminal-context>\n<file path=\"f\">fn main() {}</file>\n <selection>abc</selection>\n\nFix this menu\nSecond line"}
            ]
        })]),
        "Fix this menu"
    );
    assert_eq!(derive_title(&[]), "New chat");
}
