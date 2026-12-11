use super::*;
use std::os::unix::fs::MetadataExt;
use tempfile::TempDir;

#[test]
fn failed_commit_keeps_the_last_committed_cache() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("secrets.json");
    let committed = HashMap::from([("saved".into(), "old".into())]);
    write_store_at(&path, &committed).unwrap();
    let state = SecretsState::new("app.crynta.terax");
    let result = mutate_store_at(
        &state,
        &path,
        |map| {
            map.insert("new".into(), "value".into());
            map.remove("saved");
        },
        |_, _| Err("injected persistence failure".into()),
    );
    assert!(result.is_err());
    assert_eq!(state.cache.lock().unwrap().as_ref(), Some(&committed));
    assert_eq!(read_store_at(&path).unwrap(), committed);
}

#[test]
fn failure_after_rename_cannot_restore_a_stale_snapshot() {
    for delete in [false, true] {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("secrets.json");
        write_store_at(&path, &HashMap::from([("saved".into(), "old".into())])).unwrap();
        let state = SecretsState::new("app.crynta.terax");
        let result = mutate_store_at(
            &state,
            &path,
            |map| {
                if delete {
                    map.remove("saved");
                } else {
                    map.insert("saved".into(), "new".into());
                }
            },
            |path, candidate| {
                write_store_at(path, candidate)?;
                Err("injected directory sync failure after rename".into())
            },
        );
        assert!(result.is_err());
        mutate_store_at(
            &state,
            &path,
            |map| {
                map.insert("other".into(), "value".into());
            },
            write_store_at,
        )
        .unwrap();
        let disk = read_store_at(&path).unwrap();
        assert_eq!(
            disk.get("saved").map(String::as_str),
            if delete { None } else { Some("new") }
        );
        assert_eq!(disk.get("other").map(String::as_str), Some("value"));
        assert_eq!(state.cache.lock().unwrap().as_ref(), Some(&disk));
    }
}

#[test]
fn concurrent_mutations_commit_in_order_and_survive_reload() {
    for delete in [false, true] {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("secrets.json");
        write_store_at(&path, &HashMap::from([("b".into(), "old".into())])).unwrap();
        let state = SecretsState::new("app.crynta.terax");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (second_tx, second_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let state = &state;
            let path = &path;
            let first = scope.spawn(move || {
                mutate_store_at(
                    state,
                    path,
                    |map| {
                        map.insert("a".into(), "first".into());
                    },
                    |path, map| {
                        assert!(
                            state.cache.try_lock().is_err(),
                            "commit must own the transaction lock"
                        );
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        write_store_at(path, map)
                    },
                )
            });
            entered_rx.recv().unwrap();
            let second = scope.spawn(move || {
                second_tx.send(()).unwrap();
                mutate_store_at(
                    state,
                    path,
                    |map| {
                        if delete {
                            map.remove("b");
                        } else {
                            map.insert("b".into(), "second".into());
                        }
                    },
                    write_store_at,
                )
            });
            second_rx.recv().unwrap();
            release_tx.send(()).unwrap();
            first.join().unwrap().unwrap();
            second.join().unwrap().unwrap();
        });
        let disk = read_store_at(&path).unwrap();
        assert_eq!(disk.get("a").map(String::as_str), Some("first"));
        assert_eq!(
            disk.get("b").map(String::as_str),
            if delete { None } else { Some("second") }
        );
        assert_eq!(state.cache.lock().unwrap().as_ref(), Some(&disk));
    }
}

#[test]
fn failed_rename_leaves_no_staging_file() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("secrets.json");
    fs::create_dir(&path).unwrap();
    assert!(write_store_at(&path, &HashMap::new()).is_err());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[test]
fn key_format_is_service_double_colon_account() {
    assert_eq!(key("openai", "alice"), "openai::alice");
    assert_eq!(key("", ""), "::");
}

#[test]
fn read_store_at_missing_path_is_empty() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("nope.json");
    let map = read_store_at(&p).unwrap();
    assert!(map.is_empty());
}

#[test]
fn write_then_read_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("secrets.json");
    let mut m = HashMap::new();
    m.insert(key("svc", "alice"), "p1".into());
    m.insert(key("svc", "bob"), "p2".into());

    write_store_at(&p, &m).unwrap();
    let loaded = read_store_at(&p).unwrap();
    assert_eq!(loaded, m);
}

#[test]
fn write_uses_mode_0600() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("secrets.json");
    write_store_at(&p, &HashMap::new()).unwrap();

    let mode = fs::metadata(&p).unwrap().mode() & 0o777;
    assert_eq!(mode, 0o600, "secrets file must be user-only readable");
}

#[test]
fn write_does_not_leave_tmp_file_on_success() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("secrets.json");
    write_store_at(&p, &HashMap::new()).unwrap();

    let tmp_path = p.with_extension("json.tmp");
    assert!(
        !tmp_path.exists(),
        "tmp file must be renamed away on success"
    );
}

#[test]
fn write_overwrites_existing_atomically() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("secrets.json");

    let mut first = HashMap::new();
    first.insert("a".into(), "1".into());
    write_store_at(&p, &first).unwrap();

    let mut second = HashMap::new();
    second.insert("b".into(), "2".into());
    write_store_at(&p, &second).unwrap();

    let loaded = read_store_at(&p).unwrap();
    assert_eq!(loaded, second);
    assert!(!loaded.contains_key("a"));
}

#[test]
fn read_store_at_garbage_file_errors() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("secrets.json");
    fs::write(&p, b"not json").unwrap();
    assert!(read_store_at(&p).is_err());
}
