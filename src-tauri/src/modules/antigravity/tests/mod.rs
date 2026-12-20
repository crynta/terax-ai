use super::*;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::PathBuf;
use std::time::Instant;

fn response(groups: Value) -> Value {
    json!({
        "status": "SUCCESS", "num_turns": 0,
        "command": {"name": "usage", "data": {"groups": groups}},
        "unrelated": "discard me"
    })
}

fn group(buckets: Value) -> Value {
    response(json!([{"name":"Shared", "buckets": buckets}]))
}

#[test]
fn shared_windows_keep_their_own_units_and_absolute_reset_times() {
    let output = group(json!([
        {"id":"a", "window":"weekly", "remaining_fraction":0.25,
         "reset_time":"2028-02-29T23:59:59.999Z"},
        {"id":"b", "window":"5h", "remaining_amount":0,
         "reset_time":"2028-03-01T01:00:00+01:00"},
        {"id":"c", "disabled":true, "new_field":100}
    ]));
    let before = SystemTime::now();
    let quotas = parse(output.to_string().as_bytes()).unwrap();
    assert!(quotas.observed_at >= before && quotas.observed_at <= SystemTime::now());
    assert_eq!(quotas.groups.len(), 1);
    let shared = &quotas.groups[0];
    assert_eq!(shared.name, "Shared");
    let [a, b, c] = shared.buckets.as_slice() else {
        panic!()
    };
    assert_eq!(a.id, "a");
    assert_eq!(a.window.as_deref(), Some("weekly"));
    assert_eq!(a.remaining, Some(Remaining::Percent(25.0)));
    assert_eq!(b.window.as_deref(), Some("5h"));
    assert_eq!(b.remaining, Some(Remaining::Count(0)));
    assert_eq!(
        b.reset_at.unwrap() - a.reset_at.unwrap(),
        Duration::from_millis(1)
    );
    assert_eq!(c.disabled, Some(true));
    assert_eq!(
        (&c.window, &c.remaining, &c.reset_at),
        (&None, &None, &None)
    );
}

#[test]
fn absent_quota_is_not_a_failed_or_incomplete_response() {
    let empty = response(json!([]));
    assert!(parse(empty.to_string().as_bytes())
        .unwrap()
        .groups
        .is_empty());
    for (field, value) in [
        ("/command/name", json!("other")),
        ("/status", json!("ERROR")),
        ("/num_turns", json!(1)),
        ("/command/data", json!({})),
        ("/command/data/groups", json!([{"name":"Shared"}])),
    ] {
        let mut malformed = empty.clone();
        *malformed.pointer_mut(field).unwrap() = value;
        assert_eq!(
            parse(malformed.to_string().as_bytes()),
            Err(Error::Malformed)
        );
    }
}

#[test]
fn positional_arrays_cannot_invent_a_balance() {
    let valid = group(json!([{"id":"a","remaining_amount":42}]));
    for (field, array) in [
        ("", json!(["SUCCESS", 0, valid["command"]])),
        ("/command", json!(["usage", valid["command"]["data"]])),
        ("/command/data", json!([valid["command"]["data"]["groups"]])),
        ("/command/data/groups/0", json!(["Shared", []])),
        (
            "/command/data/groups/0/buckets/0",
            json!(["a", null, 42, null, null, null]),
        ),
    ] {
        let mut malformed = valid.clone();
        *malformed.pointer_mut(field).unwrap() = array;
        assert_eq!(
            parse(malformed.to_string().as_bytes()),
            Err(Error::Malformed)
        );
    }
}

#[test]
fn invalid_units_and_dates_are_not_reported_as_balances() {
    for bucket in [
        json!({"id":"a","remaining_fraction":25}),
        json!({"id":"a","remaining_amount":0.25}),
        json!({"id":"a","remaining_amount":-1}),
        json!({"id":"a","remaining_fraction":"10%"}),
        json!({"id":"a","remaining_fraction":0.5,"remaining_amount":1}),
        json!({"id":"a","reset_time":"2027-02-29T00:00:00Z"}),
        json!({"id":"a","reset_time":1700000000}),
        json!({"id":"a","window":"\n"}),
        json!({"id":""}),
    ] {
        let output = group(json!([bucket]));
        assert_eq!(parse(output.to_string().as_bytes()), Err(Error::Malformed));
    }
}

#[test]
fn missing_cli_and_unsafe_invocations_stop_before_spawn() {
    let profile = tempfile::tempdir().unwrap();
    let home = profile.path();
    let missing = home.join("missing.exe");
    assert_eq!(usage(&missing, home, &|| false), Err(Error::MissingCli));
    assert_eq!(usage(&missing, home, &|| true), Err(Error::Cancelled));
    assert_eq!(
        usage(Path::new("agy"), home, &|| false),
        Err(Error::InvalidContext)
    );
    #[cfg(windows)]
    assert_eq!(
        usage(&home.join("agy.cmd"), home, &|| false),
        Err(Error::InvalidContext)
    );
}

#[test]
fn dedicated_command_limits_output_and_reaps_its_workers() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("Quota café");
    fs::create_dir(&profile).unwrap();
    let cli = dir
        .path()
        .join(format!("fake agy{}", std::env::consts::EXE_SUFFIX));
    let source = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/modules/antigravity/tests/agy.rs"
    );
    assert!(Command::new("rustc")
        .args(["--edition=2021", "-C", "strip=debuginfo", source, "-o"])
        .arg(&cli)
        .status()
        .unwrap()
        .success());
    let reply = |s: &str| fs::write(profile.join("response"), s).unwrap();
    let read = || usage(&cli, &profile, &|| false);
    reply(&group(json!([{"id":"a", "remaining_fraction":0}])).to_string());
    assert_eq!(
        read().unwrap().groups[0].buckets[0].remaining,
        Some(Remaining::Percent(0.0))
    );
    for failure in ["offline", "unsupported auth", "signed out"] {
        reply(failure);
        assert_eq!(read(), Err(Error::Unavailable));
    }
    reply("{");
    assert_eq!(read(), Err(Error::Malformed));
    reply(&"x".repeat(LIMITS.stdout + 1));
    assert_eq!(read(), Err(Error::TooLarge));
    reply("stderr");
    assert_eq!(read(), Err(Error::TooLarge));

    reply("hang");
    let ready = profile.join("ready");
    for cancel in [true, false] {
        let timeout = Duration::from_secs(if cancel { 10 } else { 2 });
        let started = Instant::now();
        let result = run(&cli, &profile, &|| cancel && ready.exists(), timeout);
        assert!(started.elapsed() < timeout + Duration::from_secs(5));
        assert_eq!(
            result,
            Err(if cancel {
                Error::Cancelled
            } else {
                Error::TimedOut
            })
        );
        fs::remove_file(&ready).unwrap();
        let lock = File::options()
            .read(true)
            .write(true)
            .open(profile.join("worker.lock"))
            .unwrap();
        let start = Instant::now();
        while lock.try_lock().is_err() {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "worker still active"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
#[ignore = "requires an authorized disposable CLI profile"]
fn live_usage() {
    let cli = PathBuf::from(std::env::var_os("TERAX_AGY_CLI").expect("set TERAX_AGY_CLI"));
    let profile =
        PathBuf::from(std::env::var_os("TERAX_AGY_TEST_HOME").expect("set TERAX_AGY_TEST_HOME"));
    assert!(profile.join(".terax-quota-fixture").is_file());
    for key in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(key) {
            assert!(fs::canonicalize(home).unwrap() != fs::canonicalize(&profile).unwrap());
        }
    }
    let quotas = usage(&cli, &profile, &|| false).unwrap();
    let limits: usize = quotas.groups.iter().map(|g| g.buckets.len()).sum();
    println!("{} groups, {} limits", quotas.groups.len(), limits);
}
