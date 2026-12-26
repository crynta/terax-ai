use super::*;

#[test]
fn startup_throttle_uses_only_completed_no_update_checks_and_manual_bypasses_it() {
    let mut state = UpdaterSnapshot {
        last_check: Some(100),
        ..Default::default()
    };
    assert!(!state.begin_check(100 + STARTUP_THROTTLE_MS - 1, false));
    assert!(state.begin_check(100, true));
    assert!(!state.begin_check(101, true));
    state.finish_check(CheckResult::Failed("failed".into()));
    assert_eq!(state.last_check, Some(100));
    assert!(!state.begin_check(100 + STARTUP_THROTTLE_MS, false));
    assert!(state.dismiss());
    assert!(state.begin_check(100 + STARTUP_THROTTLE_MS, false));
    state.finish_check(CheckResult::Current { checked_at: 42 });
    assert_eq!(state.status, UpdaterStatus::Uptodate);
    assert_eq!(state.last_check, Some(42));
}

#[test]
fn native_update_is_downloaded_once_and_install_failure_can_follow_readiness() {
    let mut state = UpdaterSnapshot::default();
    assert!(state.begin_check(0, false));
    assert!(!state.dismiss());
    state.finish_check(CheckResult::Available(NativeUpdateInfo {
        version: "1.2.3".into(),
        body: None,
    }));
    assert!(state.begin_install());
    assert!(!state.begin_install());
    assert!(!state.begin_check(10, true));
    assert!(!state.dismiss());
    state.download_progress(20, None);
    state.download_progress(10, Some(30));
    assert_eq!(
        state.status,
        UpdaterStatus::Downloading {
            downloaded: 30,
            content_length: Some(30),
        }
    );
    state.finish_download();
    assert_eq!(state.status, UpdaterStatus::Ready);
    assert!(!state.begin_check(11, true));
    state.fail_install("invalid signature".into());
    assert!(matches!(state.status, UpdaterStatus::Error { .. }));
    assert_eq!(state.last_check, None);
    assert!(state.dismiss());
}

#[test]
fn check_and_download_timeouts_release_the_busy_state() {
    let mut state = UpdaterSnapshot::default();
    assert!(state.begin_check(0, true));
    state.finish_check(CheckResult::Failed("metadata request timed out".into()));
    assert!(matches!(state.status, UpdaterStatus::Error { .. }));
    assert!(state.begin_check(1, true));
    state.finish_check(CheckResult::Available(NativeUpdateInfo {
        version: "1.2.3".into(),
        body: None,
    }));
    assert!(state.begin_install());
    state.download_progress(20, Some(100));
    state.fail_install("package download timed out".into());
    assert!(matches!(state.status, UpdaterStatus::Error { .. }));
    assert!(state.dismiss());
    assert!(state.begin_check(2, true));
}

#[test]
fn linux_update_is_manual_and_dismissible() {
    let mut state = UpdaterSnapshot::default();
    state.begin_check(0, true);
    state.finish_check(CheckResult::ManualAvailable(ManualUpdateInfo {
        version: "2".into(),
        current_version: "1".into(),
        body: String::new(),
        release_url: "https://github.com/crynta/terax-ai/releases/tag/v2".into(),
    }));
    assert!(!state.begin_install());
    assert!(state.dismiss());
    assert_eq!(state.status, UpdaterStatus::Idle);
    assert_eq!(state.last_check, None);
}

#[test]
fn linux_version_order_is_numeric_with_zero_padding_and_no_prerelease_ordering() {
    assert!(is_newer("v1.10.0-beta", "1.9"));
    assert!(!is_newer("1.1.0-beta", "1.1"));
    assert!(!is_newer("v1.1", "1.1.1"));
    assert!(is_newer("1.1.1+build", "1.1"));
    assert!(is_newer("1.0.0.1", "1"));
}

#[test]
fn topic_wire_shape_matches_webview() {
    let state = UpdaterSnapshot {
        status: UpdaterStatus::Downloading {
            downloaded: 8,
            content_length: None,
        },
        last_check: Some(42),
    };
    assert_eq!(
        serde_json::to_value(state).unwrap(),
        serde_json::json!({
            "status": { "kind": "downloading", "downloaded": 8, "contentLength": null },
            "lastCheck": 42,
        })
    );
}

fn working() -> Loss {
    Loss {
        kind: crate::workspace::close::LossKind::Working,
        name: Some("Fix the login".into()),
        agent: Some("claude".into()),
        folder: None,
        leaf_id: Some(1),
        tab_id: None,
    }
}

#[test]
fn a_restart_waits_for_work_and_gives_notice_only_after_a_wait() {
    assert!(Patience::default().may_restart(&[], 0));
    let mut patience = Patience::default();
    assert!(!patience.may_restart(&[working()], 0));
    assert!(!patience.may_restart(&[], 1_000));
    // New work began in the meantime, so the notice starts again.
    assert!(!patience.may_restart(&[working()], 10_000));
    assert!(!patience.may_restart(&[], 12_000));
    assert!(!patience.may_restart(&[], 26_999));
    assert!(patience.may_restart(&[], 27_000));
}

#[test]
fn a_waiting_update_can_be_put_off_or_installed() {
    let waiting = || {
        let mut state = UpdaterSnapshot {
            status: UpdaterStatus::Downloading {
                downloaded: 1,
                content_length: None,
            },
            last_check: None,
        };
        assert!(state.wait(vec![working()]));
        assert!(!state.wait(vec![working()]));
        // A check must not throw the download away.
        assert!(!state.begin_check(u64::MAX, true));
        state
    };
    let mut later = waiting();
    assert!(later.dismiss());
    assert_eq!(later.status, UpdaterStatus::Idle);
    assert!(!later.wait(vec![]));
    let mut now = waiting();
    now.finish_download();
    assert_eq!(now.status, UpdaterStatus::Ready);
}
