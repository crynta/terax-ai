use super::*;

fn json(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn save(root: &Path, id: &str, text: &str) -> Result<(), String> {
    write_messages(root, id, text.as_bytes(), false, false)
}

fn read(root: &Path, id: &str) -> Option<String> {
    read_messages(root, id)
        .unwrap()
        .map(|bytes| String::from_utf8(bytes).unwrap())
}

#[test]
fn messages_are_independent_atomic_files_and_missing_sessions_are_empty() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(read(root.path(), "one"), None);
    save(root.path(), "one", r#"[{"text":"old"}]"#).unwrap();
    save(root.path(), "two", r#"[{"text":"other"}]"#).unwrap();
    save(root.path(), "one", r#"[{"text":"new"}]"#).unwrap();
    assert_eq!(
        read(root.path(), "one").as_deref(),
        Some(r#"[{"text":"new"}]"#)
    );
    assert_eq!(
        read(root.path(), "two").as_deref(),
        Some(r#"[{"text":"other"}]"#)
    );
    let mut names: Vec<_> = fs::read_dir(root.path().join("conversations"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "session-one.json",
            "session-one.json.bak",
            "session-two.json"
        ],
        "only the files and one previous version; no temporary files"
    );
}

#[test]
fn bytes_are_written_verbatim_without_reserialization() {
    let root = tempfile::tempdir().unwrap();
    let exact = "[ {\"b\": 1,\n \"a\" : \"\\u00e9\"} ]\n";
    save(root.path(), "one", exact).unwrap();
    assert_eq!(read(root.path(), "one").as_deref(), Some(exact));
}

#[test]
fn validation_rejects_anything_but_one_complete_json_array() {
    for good in ["[]", " [1, 2] \n", r#"[{"a":[{}]}]"#] {
        assert!(validate_conversation(good.as_bytes()).is_ok(), "{good}");
    }
    for bad in [
        "",
        "{}",
        "null",
        "[",
        "[1,]",
        "[] []",
        "[1] x",
        "\"[]\"",
        "[\"\u{0}\"]",
    ] {
        assert!(validate_conversation(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(
        validate_conversation(&[b'[', 0xff, b']']).is_err(),
        "invalid UTF-8"
    );
    // Skipping values is iterative, so pathological nesting cannot overflow
    // the small blocking-pool stack.
    let nested = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    assert!(validate_conversation(nested.as_bytes()).is_ok());
    assert!(validate_conversation(&nested.as_bytes()[1..]).is_err());
    let oversized = vec![b' '; MAX_CONVERSATION_BYTES + 1];
    assert!(validate_conversation(&oversized)
        .unwrap_err()
        .contains("exceeds"));
}

#[test]
fn invalid_ids_and_non_arrays_never_reach_the_disk() {
    let root = tempfile::tempdir().unwrap();
    for id in ["", "../escape", "a/b", "a\\b", ".", &"x".repeat(129)] {
        assert!(message_path(root.path(), id).is_err(), "{id:?}");
        assert!(save(root.path(), id, "[]").is_err(), "{id:?}");
    }
    assert_eq!(
        message_path(root.path(), "CON")
            .unwrap()
            .file_name()
            .unwrap(),
        "session-CON.json"
    );
    assert!(save(root.path(), "one", "{}").is_err());
    assert!(!root.path().join("conversations").exists());
}

#[test]
fn a_corrupt_file_is_quarantined_so_other_sessions_and_later_saves_still_work() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "good", "[1]").unwrap();
    save(root.path(), "bad", "[2]").unwrap();
    let bad = message_path(root.path(), "bad").unwrap();
    fs::write(&bad, b"{ not json").unwrap();

    let error = read_messages(root.path(), "bad").unwrap_err();
    assert!(error.starts_with("corrupt:"), "{error}");
    assert_eq!(fs::read(quarantine_path(&bad)).unwrap(), b"{ not json");
    assert!(!bad.exists());

    assert_eq!(read(root.path(), "good").as_deref(), Some("[1]"));
    assert_eq!(
        read(root.path(), "bad"),
        None,
        "the damaged session reads as empty now"
    );
    save(root.path(), "bad", "[3]").unwrap();
    assert_eq!(read(root.path(), "bad").as_deref(), Some("[3]"));
    assert!(
        quarantine_path(&bad).exists(),
        "the damaged copy is kept for recovery"
    );
}

#[test]
fn deleting_a_session_also_removes_its_quarantined_copy() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    let path = message_path(root.path(), "one").unwrap();
    fs::write(&path, b"broken").unwrap();
    let _ = read_messages(root.path(), "one");
    assert!(quarantine_path(&path).exists());
    delete_messages(root.path(), "one").unwrap();
    assert!(!quarantine_path(&path).exists());
    delete_messages(root.path(), "one").expect("deleting nothing is fine");
}

#[test]
fn migration_preserves_a_backup_and_never_overwrites_newer_messages() {
    let root = tempfile::tempdir().unwrap();
    let legacy = br#"{"messages:one":[{"text":"legacy"}]}"#;
    fs::write(root.path().join(LEGACY_STORE), legacy).unwrap();
    write_messages(
        root.path(),
        "one",
        &json(r#"[{"text":"legacy"}]"#),
        true,
        false,
    )
    .unwrap();
    save(root.path(), "one", r#"[{"text":"newer"}]"#).unwrap();
    write_messages(
        root.path(),
        "one",
        &json(r#"[{"text":"legacy"}]"#),
        true,
        false,
    )
    .unwrap();
    assert_eq!(
        read(root.path(), "one").as_deref(),
        Some(r#"[{"text":"newer"}]"#)
    );
    assert_eq!(fs::read(root.path().join(LEGACY_BACKUP)).unwrap(), legacy);
}

#[test]
fn a_corrupt_target_fails_migration_without_discarding_legacy_data() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(LEGACY_STORE), b"{}").unwrap();
    fs::create_dir(root.path().join("conversations")).unwrap();
    let target = message_path(root.path(), "one").unwrap();
    fs::write(&target, b"invalid").unwrap();
    let result = write_messages(root.path(), "one", &json("[]"), true, false);
    assert!(result.unwrap_err().starts_with("corrupt:"));
    assert_eq!(fs::read(quarantine_path(&target)).unwrap(), b"invalid");
    assert!(root.path().join(LEGACY_BACKUP).exists());
}

fn legacy_with(root: &Path, text: &str) -> PathBuf {
    fs::write(root.join(LEGACY_STORE), text).unwrap();
    root.join(LEGACY_BACKUP)
}

#[test]
fn the_backup_is_removed_only_after_every_migrated_session_reads_back() {
    let root = tempfile::tempdir().unwrap();
    let backup = legacy_with(
        root.path(),
        r#"{"messages:a":[1],"messages:b":[2],"sessions":[]}"#,
    );
    write_messages(root.path(), "a", &json("[1]"), true, false).unwrap();
    write_messages(root.path(), "b", &json("[2]"), true, false).unwrap();
    assert!(backup.exists());

    let ids = vec!["a".to_string(), "b".to_string(), "missing".to_string()];
    assert_eq!(finish_migration(root.path(), &ids), Ok(false));
    assert!(backup.exists(), "an unverifiable session keeps the backup");

    fs::write(message_path(root.path(), "b").unwrap(), b"torn").unwrap();
    assert_eq!(
        finish_migration(root.path(), &["a".into(), "b".into()]),
        Ok(false)
    );
    assert!(
        backup.exists(),
        "an unreadable migrated file keeps the backup"
    );

    save(root.path(), "b", "[2]").unwrap();
    assert_eq!(
        finish_migration(root.path(), &["a".into(), "b".into()]),
        Ok(true)
    );
    assert!(!backup.exists());
    assert_eq!(
        finish_migration(root.path(), &["a".into()]),
        Ok(true),
        "idempotent"
    );
}

#[test]
fn the_backup_itself_decides_what_must_have_migrated_not_the_caller() {
    let root = tempfile::tempdir().unwrap();
    let backup = legacy_with(
        root.path(),
        r#"{"messages:a":[1],"messages:b":[2],"messages:c":[3]}"#,
    );
    write_messages(root.path(), "a", &json("[1]"), true, false).unwrap();
    assert!(backup.exists());

    // The caller names only the conversation that did migrate.
    assert_eq!(finish_migration(root.path(), &["a".into()]), Ok(false));
    assert!(backup.exists(), "b and c have no file yet");
    // An id the backup does not hold cannot stand in for one it does.
    assert_eq!(
        finish_migration(root.path(), &["a".into(), "x".into()]),
        Ok(false)
    );
    write_messages(root.path(), "b", &json("[2]"), true, false).unwrap();
    assert_eq!(
        finish_migration(root.path(), &["a".into(), "b".into()]),
        Ok(false)
    );
    assert!(backup.exists(), "c is still missing");

    write_messages(root.path(), "c", &json("[3]"), true, false).unwrap();
    assert_eq!(finish_migration(root.path(), &["a".into()]), Ok(true));
    assert!(!backup.exists());
}

#[test]
fn an_empty_id_list_is_refused_and_removes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let backup = legacy_with(root.path(), r#"{"messages:a":[1]}"#);
    write_messages(root.path(), "a", &json("[1]"), true, false).unwrap();
    let error = finish_migration(root.path(), &[]).unwrap_err();
    assert!(error.contains("no migrated"), "{error}");
    assert!(backup.exists());
}

#[test]
fn entries_that_never_became_files_do_not_block_removing_the_backup() {
    let root = tempfile::tempdir().unwrap();
    let backup = legacy_with(
        root.path(),
        r#"{"messages:a":[1],"messages:bad id":[1],"messages:text":"x","messages:nothing":null,"messages:obj":{},"messages:":[],"other:a":[1],"sessions":[{"id":"a"}]}"#,
    );
    write_messages(root.path(), "a", &json("[1]"), true, false).unwrap();
    assert!(backup.exists());
    assert_eq!(finish_migration(root.path(), &["a".into()]), Ok(true));
    assert!(!backup.exists());
}

#[test]
fn an_unreadable_backup_cannot_be_verified_so_it_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let backup = root.path().join(LEGACY_BACKUP);
    write_messages(root.path(), "a", &json("[1]"), false, false).unwrap();
    for text in ["not json", "[]", "\"x\"", "{\"messages:a\": [1"] {
        fs::write(&backup, text).unwrap();
        assert_eq!(
            finish_migration(root.path(), &["a".into()]),
            Ok(false),
            "{text}"
        );
        assert!(backup.exists());
    }
}

#[test]
fn an_old_leftover_backup_is_pruned_but_a_recent_one_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    assert_eq!(
        prune_backup(root.path(), 7 * day, SystemTime::now()),
        Ok(false)
    );
    fs::write(root.path().join(LEGACY_BACKUP), b"{}").unwrap();
    assert_eq!(
        prune_backup(root.path(), 7 * day, SystemTime::now()),
        Ok(false)
    );
    assert!(root.path().join(LEGACY_BACKUP).exists());
    let later = SystemTime::now() + 8 * day;
    assert_eq!(prune_backup(root.path(), 7 * day, later), Ok(true));
    assert!(!root.path().join(LEGACY_BACKUP).exists());
}

#[test]
fn deleting_a_session_scrubs_its_text_from_the_backup() {
    let root = tempfile::tempdir().unwrap();
    let legacy = r#"{"sessions":[{"id":"a"}],"messages:a":[{"text":"secret"}],"messages:b":[{"text":"keep"}]}"#;
    fs::write(root.path().join(LEGACY_STORE), legacy).unwrap();
    write_messages(root.path(), "a", &json("[1]"), true, false).unwrap();
    write_messages(root.path(), "b", &json("[2]"), true, false).unwrap();

    delete_messages(root.path(), "a").unwrap();
    let backup = fs::read_to_string(root.path().join(LEGACY_BACKUP)).unwrap();
    assert!(!backup.contains("secret"));
    assert!(backup.contains("keep"));
    assert!(!message_path(root.path(), "a").unwrap().exists());

    delete_messages(root.path(), "b").unwrap();
    assert!(
        !root.path().join(LEGACY_BACKUP).exists(),
        "the backup goes once it holds no conversations"
    );
}

#[test]
fn an_unparseable_backup_does_not_survive_a_session_delete() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(LEGACY_BACKUP), b"not json at all").unwrap();
    delete_messages(root.path(), "a").unwrap();
    assert!(!root.path().join(LEGACY_BACKUP).exists());
}

#[test]
fn replacing_an_existing_session_leaves_no_partial_file_even_when_not_durable() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    let big = format!("[{}]", "0,".repeat(200_000) + "0");
    save(root.path(), "one", &big).unwrap();
    assert_eq!(read(root.path(), "one").unwrap().len(), big.len());
    write_messages(root.path(), "one", b"[2]", false, true).unwrap();
    assert_eq!(read(root.path(), "one").as_deref(), Some("[2]"));
}

fn bak(root: &Path, id: &str) -> PathBuf {
    backup_path(&message_path(root, id).unwrap())
}

#[test]
fn each_replace_keeps_exactly_the_previous_version() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    assert!(!bak(root.path(), "one").exists(), "nothing to keep yet");
    save(root.path(), "one", "[2]").unwrap();
    assert_eq!(fs::read(bak(root.path(), "one")).unwrap(), b"[1]");
    save(root.path(), "one", "[3]").unwrap();
    assert_eq!(fs::read(bak(root.path(), "one")).unwrap(), b"[2]");
    assert_eq!(read(root.path(), "one").as_deref(), Some("[3]"));
    write_messages(root.path(), "one", b"[4]", false, true).unwrap();
    assert_eq!(fs::read(bak(root.path(), "one")).unwrap(), b"[3]");
}

#[test]
fn data_is_flushed_before_it_is_renamed_into_place_at_every_durability_level() {
    for (durable, expected) in [(false, Flush::Routine), (true, Flush::Full)] {
        let root = tempfile::tempdir().unwrap();
        let path = message_path(root.path(), "one").unwrap();
        atomic_write(
            &path,
            b"[\"old\"]",
            Commit {
                replace: true,
                durable: false,
                keep_previous: true,
            },
        )
        .unwrap();
        let parent = path.parent().unwrap();
        let mut temporary = tempfile::NamedTempFile::new_in(parent).unwrap();
        temporary.write_all(b"[\"new\"]").unwrap();
        let temporary_path = temporary.path().to_path_buf();
        let seen = std::cell::RefCell::new(Vec::new());
        commit_with(
            temporary,
            &path,
            Commit {
                replace: true,
                durable,
                keep_previous: true,
            },
            |file, level| {
                // The flush sees the complete new data while the main file
                // still holds the old version: it precedes the rename.
                let mut contents = String::new();
                let mut file = file.try_clone().unwrap();
                file.seek(SeekFrom::Start(0)).unwrap();
                file.read_to_string(&mut contents).unwrap();
                seen.borrow_mut().push((
                    level,
                    contents,
                    fs::read_to_string(&path).unwrap(),
                    temporary_path.exists(),
                ));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            seen.into_inner(),
            [(
                expected,
                "[\"new\"]".to_string(),
                "[\"old\"]".to_string(),
                true
            )]
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "[\"new\"]");
    }
}

#[test]
fn a_failed_flush_aborts_the_save_and_leaves_the_existing_file_untouched() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    save(root.path(), "one", "[2]").unwrap();
    let path = message_path(root.path(), "one").unwrap();
    let mut temporary = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    temporary.write_all(b"[3]").unwrap();
    let result = commit_with(
        temporary,
        &path,
        Commit {
            replace: true,
            durable: false,
            keep_previous: true,
        },
        |_, _| Err(std::io::Error::other("disk full")),
    );
    assert!(result.unwrap_err().contains("disk full"));
    assert_eq!(read(root.path(), "one").as_deref(), Some("[2]"));
    assert_eq!(fs::read(bak(root.path(), "one")).unwrap(), b"[1]");
}

#[test]
fn the_real_flushes_succeed_on_a_real_file() {
    let root = tempfile::tempdir().unwrap();
    let file = fs::File::create(root.path().join("f")).unwrap();
    flush_file(&file, Flush::Routine).unwrap();
    flush_file(&file, Flush::Full).unwrap();
}

#[test]
fn a_torn_main_file_falls_back_to_the_previous_version_and_is_quarantined() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", r#"[{"text":"first"}]"#).unwrap();
    save(root.path(), "one", r#"[{"text":"second"}]"#).unwrap();
    let path = message_path(root.path(), "one").unwrap();
    fs::write(&path, br#"[{"text":"sec"#).unwrap();

    assert_eq!(
        read(root.path(), "one").as_deref(),
        Some(r#"[{"text":"first"}]"#),
        "the previous version is served instead of an error"
    );
    assert_eq!(
        fs::read(quarantine_path(&path)).unwrap(),
        br#"[{"text":"sec"#,
        "the damaged file is kept for recovery"
    );
    // The main file is whole again, so later loads and saves are ordinary.
    assert_eq!(fs::read(&path).unwrap(), br#"[{"text":"first"}]"#);
    assert_eq!(
        read(root.path(), "one").as_deref(),
        Some(r#"[{"text":"first"}]"#)
    );
    save(root.path(), "one", r#"[{"text":"third"}]"#).unwrap();
    assert_eq!(
        read(root.path(), "one").as_deref(),
        Some(r#"[{"text":"third"}]"#)
    );
}

#[test]
fn a_zero_length_main_file_after_power_loss_does_not_lose_the_conversation() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    save(root.path(), "one", "[2]").unwrap();
    fs::write(message_path(root.path(), "one").unwrap(), b"").unwrap();
    assert_eq!(read(root.path(), "one").as_deref(), Some("[1]"));
}

#[test]
fn a_crash_between_keeping_the_previous_version_and_publishing_the_new_one_is_recoverable() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    save(root.path(), "one", "[2]").unwrap();
    let path = message_path(root.path(), "one").unwrap();
    fs::rename(&path, backup_path(&path)).unwrap();
    assert!(!path.exists());
    assert_eq!(read(root.path(), "one").as_deref(), Some("[2]"));
    assert!(path.exists(), "restored as the main file");
}

#[test]
fn a_conversation_with_both_files_unreadable_is_reported_once_then_starts_fresh() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    save(root.path(), "one", "[2]").unwrap();
    let path = message_path(root.path(), "one").unwrap();
    fs::write(&path, b"{ nope").unwrap();
    fs::write(backup_path(&path), b"[ also nope").unwrap();

    let error = read_messages(root.path(), "one").unwrap_err();
    assert!(error.starts_with("corrupt:"), "{error}");
    assert!(quarantine_path(&path).exists());
    assert!(quarantine_path(&backup_path(&path)).exists());
    assert_eq!(read(root.path(), "one"), None);
    save(root.path(), "one", "[3]").unwrap();
    assert_eq!(read(root.path(), "one").as_deref(), Some("[3]"));
}

#[test]
fn a_torn_main_file_is_not_rotated_over_a_good_previous_version() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    save(root.path(), "one", "[2]").unwrap();
    let path = message_path(root.path(), "one").unwrap();
    for torn in [&b""[..], b"[2", b"   ", b"{\"a\":1}", &[0u8; 4096][..]] {
        fs::write(&path, torn).unwrap();
        save(root.path(), "one", "[9]").unwrap();
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"[1]", "{torn:?}");
        assert_eq!(read(root.path(), "one").as_deref(), Some("[9]"));
        fs::write(&path, b"[2]").unwrap();
    }
}

#[test]
fn plausibility_checks_only_the_edges_of_large_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("big.json");
    let big = format!("[{}0]", "0,".repeat(5_000_000));
    fs::write(&path, &big).unwrap();
    assert!(looks_complete(&path));
    fs::write(&path, &big[..big.len() - 1]).unwrap();
    assert!(!looks_complete(&path));
    fs::write(&path, "  \n[1]\n  ").unwrap();
    assert!(looks_complete(&path));
    assert!(!looks_complete(&root.path().join("missing.json")));
}

#[test]
fn deleting_a_session_removes_its_previous_version_so_it_cannot_resurface() {
    let root = tempfile::tempdir().unwrap();
    save(root.path(), "one", "[1]").unwrap();
    save(root.path(), "one", "[2]").unwrap();
    let path = message_path(root.path(), "one").unwrap();
    fs::write(&path, b"torn").unwrap();
    let _ = read_messages(root.path(), "one");
    fs::write(&path, b"torn again").unwrap();
    fs::write(backup_path(&path), b"also torn").unwrap();
    let _ = read_messages(root.path(), "one");
    save(root.path(), "one", "[3]").unwrap();
    save(root.path(), "one", "[4]").unwrap();

    delete_messages(root.path(), "one").unwrap();
    assert_eq!(
        fs::read_dir(root.path().join("conversations"))
            .unwrap()
            .count(),
        0,
        "nothing of the conversation is left"
    );
    assert_eq!(read(root.path(), "one"), None);
}

#[test]
fn migration_and_the_legacy_copy_never_gain_previous_versions() {
    let root = tempfile::tempdir().unwrap();
    let legacy = r#"{"messages:a":[1],"messages:b":[2]}"#;
    fs::write(root.path().join(LEGACY_STORE), legacy).unwrap();
    write_messages(root.path(), "a", &json("[1]"), true, true).unwrap();
    write_messages(root.path(), "b", &json("[2]"), true, true).unwrap();
    delete_messages(root.path(), "a").unwrap();
    let names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        names.iter().all(|name| !name.ends_with(".bak")),
        "{names:?}"
    );
    assert!(!bak(root.path(), "b").exists());
}

#[test]
fn options_deserialize_with_defaults_so_a_plain_save_is_not_durable() {
    let options: SaveOptions = serde_json::from_str(r#"{"id":"s-1"}"#).unwrap();
    assert!(!options.migrate && !options.durable);
    let options: SaveOptions =
        serde_json::from_str(r#"{"id":"s-1","durable":true,"migrate":true}"#).unwrap();
    assert!(options.migrate && options.durable);
}
