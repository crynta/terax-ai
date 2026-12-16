use std::fs;

use super::*;
use crate::modules::ai_sessions::{backup_path, quarantine_path};

const FIXTURE: &[u8] =
    include_bytes!("../../../../crates/terax-ai/src/history/tests/ui-messages.json");

#[test]
fn migration_keeps_the_original_and_recovery_accepts_a_versioned_backup() {
    let root = tempfile::tempdir().unwrap();
    let path = message_path(root.path(), "old").unwrap();
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, FIXTURE).unwrap();
    let bytes = read_messages(root.path(), "old").unwrap().unwrap();
    let conversation = upgrade_file(&path, &bytes).unwrap();
    assert_eq!(fs::read(sibling(&path, ".v1.bak")).unwrap(), FIXTURE);
    assert_eq!(
        Conversation::decode(&fs::read(&path).unwrap()).unwrap().1,
        Format::Versioned
    );

    write_versioned(&path, &Conversation::new(Vec::new()), true, true).unwrap();
    assert!(backup_path(&path).is_file());
    fs::write(&path, b"{\"version\":2,\"messages\":[").unwrap();
    let recovered = read_messages(root.path(), "old").unwrap().unwrap();
    assert_eq!(Conversation::decode(&recovered).unwrap().0, conversation);
    assert!(quarantine_path(&path).exists());

    delete_messages(root.path(), "old").unwrap();
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 0);
}

#[test]
fn newer_formats_are_preserved_even_when_a_legacy_backup_exists() {
    let root = tempfile::tempdir().unwrap();
    let path = message_path(root.path(), "newer").unwrap();
    fs::create_dir(path.parent().unwrap()).unwrap();
    let future = br#"{"version":4,"events":[]}"#;
    fs::write(backup_path(&path), FIXTURE).unwrap();
    fs::write(&path, future).unwrap();
    assert!(read_messages(root.path(), "newer")
        .unwrap_err()
        .contains("unsupported conversation version 4"));
    assert_eq!(fs::read(&path).unwrap(), future);
    assert!(!quarantine_path(&path).exists());
}

#[test]
fn legacy_saves_keep_the_versioned_envelope_and_cannot_overwrite_a_future_version() {
    let root = tempfile::tempdir().unwrap();
    let path = message_path(root.path(), "old").unwrap();
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, FIXTURE).unwrap();
    let previous = upgrade_file(&path, FIXTURE).unwrap();

    let updated = br#"[{"role":"user","id":"u2","parts":[{"type":"text","text":"Next"}]}]"#;
    crate::modules::ai_sessions::write_messages(root.path(), "old", updated, false, false).unwrap();
    let (changed, format) = Conversation::decode(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(format, Format::Versioned);
    assert_eq!(changed.messages[0]["id"], "u2");
    assert_eq!(
        Conversation::decode(&fs::read(backup_path(&path)).unwrap())
            .unwrap()
            .0,
        previous
    );
    assert_eq!(fs::read(sibling(&path, ".v1.bak")).unwrap(), FIXTURE);

    let future = br#"{"version":4,"events":[]}"#;
    fs::write(&path, future).unwrap();
    assert!(
        crate::modules::ai_sessions::write_messages(root.path(), "old", updated, false, false)
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), future);
}

#[test]
fn file_edges_distinguish_canonical_envelopes_from_torn_or_foreign_files() {
    let root = tempfile::tempdir().unwrap();
    let path = message_path(root.path(), "edges").unwrap();
    fs::create_dir(path.parent().unwrap()).unwrap();
    let encoded = Conversation::new(vec![serde_json::json!({"text": "a".repeat(512)})])
        .encode()
        .unwrap();
    fs::write(&path, &encoded).unwrap();
    assert!(file_edges(&path) == FileEdges::Current);
    fs::write(&path, &encoded[..encoded.len() - 1]).unwrap();
    assert!(file_edges(&path) == FileEdges::Unknown);
    fs::write(&path, br#"{"version":3,"messages":[]}"#).unwrap();
    assert!(file_edges(&path) == FileEdges::OtherObject);
}

#[test]
fn durable_saves_refresh_named_sessions_and_partial_checkpoints_keep_the_timestamp() {
    let mut session = session_meta("old", "Project".into());
    session.updated_at = 1;
    let conversation = Conversation::new(Vec::new());
    assert!(!update_after_save(&mut session, &conversation, false));
    assert_eq!(session.updated_at, 1);
    assert!(update_after_save(&mut session, &conversation, true));
    assert_eq!(session.title, "Project");
    assert!(session.updated_at > 1);
}
