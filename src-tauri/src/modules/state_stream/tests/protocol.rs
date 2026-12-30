use super::*;
use tauri::http::Method;

#[derive(Default)]
struct Demand {
    changes: std::cell::RefCell<Vec<(String, bool)>>,
}

impl TopicDemand for Demand {
    fn set_demand(&self, _: &str, topic: &str, subscribed: bool) -> bool {
        if topic == "git:unknown" {
            return false;
        }
        self.changes
            .borrow_mut()
            .push((topic.to_owned(), subscribed));
        true
    }

    fn close_window(&self, _: &str) {}
}

#[derive(Default)]
struct ScopedDemand {
    topics: std::cell::RefCell<BTreeSet<(String, String)>>,
}

impl TopicDemand for ScopedDemand {
    fn set_demand(&self, label: &str, topic: &str, subscribed: bool) -> bool {
        if !allows_topic(label, topic) {
            return false;
        }
        if topic == crate::modules::attention::TOPIC || topic.starts_with("orchestration:") {
            crate::modules::orchestration::update_demand(
                &mut self.topics.borrow_mut(),
                label,
                topic,
                subscribed,
            );
        }
        true
    }

    fn close_window(&self, _: &str) {}
}

#[test]
fn settings_subscription_scope_and_close_preserve_main_demand() {
    let state = StateStream::default();
    let demand = ScopedDemand::default();
    state.page_started("main", &demand);
    let main_token = state.open(state.admit_open("main").unwrap(), &demand).unwrap();
    state.page_started("settings", &demand);
    let settings_token = state
        .open(state.admit_open("settings").unwrap(), &demand)
        .unwrap();

    // Settings may subscribe only to orchestration:summary.
    assert!(state
        .set_subscribed(
            "settings",
            "orchestration:summary".into(),
            &settings_token,
            true,
            &demand
        )
        .is_ok());
    for denied in [
        "orchestration:agents",
        "orchestration:prompts",
        crate::modules::attention::TOPIC,
    ] {
        assert!(state
            .set_subscribed("settings", denied.into(), &settings_token, true, &demand)
            .is_err());
    }

    // Both windows hold summary; main also holds attention.
    assert!(state
        .set_subscribed(
            "main",
            "orchestration:summary".into(),
            &main_token,
            true,
            &demand
        )
        .is_ok());
    assert!(state
        .set_subscribed(
            "main",
            crate::modules::attention::TOPIC.into(),
            &main_token,
            true,
            &demand
        )
        .is_ok());
    assert!(crate::modules::orchestration::has_orchestration_demand(
        &demand.topics.borrow()
    ));

    // Closing Settings detaches only Settings's subscription; main retains demand.
    state.close("settings", &demand);
    assert!(crate::modules::orchestration::has_orchestration_demand(
        &demand.topics.borrow()
    ));

    // Unsubscribing main's final non-attention topic drops demand even with attention left.
    assert!(state
        .set_subscribed(
            "main",
            "orchestration:summary".into(),
            &main_token,
            false,
            &demand
        )
        .is_ok());
    assert!(!crate::modules::orchestration::has_orchestration_demand(
        &demand.topics.borrow()
    ));
}

fn open(state: &StateStream, label: &str, demand: &Demand) -> String {
    state
        .open(state.admit_open(label).unwrap(), demand)
        .unwrap()
}

const APP_ORIGIN: &[u8] = b"tauri://localhost";

fn check(
    state: &StateStream,
    label: &str,
    origin: &[u8],
    body: &[u8],
) -> Admission<(), PollRequest> {
    admit(
        &AllowedOrigins::for_app(None, false, false),
        &state.tokens,
        &Incoming {
            label,
            method: &Method::POST,
            path: "/poll",
            origin: Some(origin),
            body,
        },
    )
}

fn body(token: &str, since: u64) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({ "token": token, "since": since })).unwrap()
}

#[test]
fn admission_checks_origin_token_webview_and_length() {
    let state = StateStream::default();
    let demand = Demand::default();
    state.page_started("main", &demand);
    let token = open(&state, "main", &demand);
    let request = body(&token, 1);
    let app = |body: &[u8]| check(&state, "main", APP_ORIGIN, body);
    assert!(matches!(
        app(&request),
        Admission::Forward { request: PollRequest { since: 1, .. }, origin, .. }
            if origin.as_bytes() == APP_ORIGIN
    ));
    for (admission, expected, named) in [
        (
            check(&state, "main", b"https://outside.example", &request),
            StatusCode::FORBIDDEN,
            false,
        ),
        (
            check(&state, "settings", APP_ORIGIN, &request),
            StatusCode::FORBIDDEN,
            true,
        ),
        (
            app(&body("0000000000000000", 1)),
            StatusCode::FORBIDDEN,
            true,
        ),
        (
            app(&[b' '; MAX_REQUEST_BYTES + 1]),
            StatusCode::PAYLOAD_TOO_LARGE,
            true,
        ),
        (app(b"{}"), StatusCode::BAD_REQUEST, true),
    ] {
        assert!(matches!(
            admission,
            Admission::Reject { status, origin, .. }
                if status == expected && origin.is_some() == named
        ));
    }
    assert_eq!(
        response(StatusCode::OK, Vec::new(), Some("tauri://localhost")).headers()
            [header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "tauri://localhost"
    );
}

#[tokio::test(start_paused = true)]
async fn admitted_old_token_cannot_poll_new_generation_and_poll_keeps_alive() {
    let state = StateStream::default();
    let demand = Demand::default();
    state.page_started("main", &demand);
    let token = open(&state, "main", &demand);
    let stale = decode(&body(&token, 0)).unwrap().1;
    let opened = open(&state, "main", &demand);
    assert!(state
        .set_subscribed("main", "agents".into(), &token, true, &demand)
        .is_err());
    let current = |since| decode(&body(&opened, since)).unwrap().1;
    assert_eq!(poll(&state, "main", stale).await.0, StatusCode::GONE);
    let (status, payload) = poll(&state, "main", current(0)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
        serde_json::json!({"rev": 1, "snapshot": true, "frames": []})
    );
    let now = tokio::time::Instant::now();
    let (status, payload) = poll(&state, "main", current(1)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(now.elapsed(), KEEPALIVE);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
        serde_json::json!({"rev": 1, "snapshot": false, "frames": []})
    );
}

#[test]
fn demand_tracks_actual_membership_through_reopen_close_and_stale_commands() {
    let state = StateStream::default();
    let demand = Demand::default();
    state.page_started("main", &demand);
    state.page_started("settings", &demand);
    let first = open(&state, "main", &demand);
    let second = open(&state, "settings", &demand);
    let subscribe = |label, topic: &str, token, active| {
        state.set_subscribed(label, topic.to_owned(), token, active, &demand)
    };
    assert!(subscribe("main", "git:unknown", &first, true).is_err());
    let oversized = format!("git:{}", "x".repeat(256));
    assert_eq!(
        subscribe("main", &oversized, &first, true),
        Err("invalid state topic")
    );
    assert_eq!(
        demand.changes.take(),
        [(oversized.clone(), true), (oversized, false)]
    );
    for _ in 0..2 {
        subscribe("main", "git:r", &first, true).unwrap();
    }
    subscribe("settings", "git:r", &second, true).unwrap();
    let new = open(&state, "main", &demand);
    assert!(state
        .with_open_window("main", &first, || panic!("stale registration"))
        .is_err());
    assert_eq!(state.with_open_window("main", &new, || 42), Ok(42));
    assert!(subscribe("main", "git:r", &first, true).is_err());
    subscribe("main", "git:r", &new, false).unwrap();
    state.close("settings", &demand);
    state.close("settings", &demand);
    assert_eq!(
        demand.changes.take(),
        [
            ("git:r".into(), true),
            ("git:r".into(), true),
            ("git:r".into(), false),
            ("git:r".into(), false)
        ]
    );
}

#[test]
fn workspace_topics_are_readable_only_by_main() {
    let state = StateStream::default();
    let demand = Demand::default();
    state.page_started("main", &demand);
    state.page_started("settings", &demand);
    let main = open(&state, "main", &demand);
    let settings = open(&state, "settings", &demand);
    for topic in ["workspace", "space:default", "workspace-diff:1"] {
        assert_eq!(
            state.set_subscribed("settings", topic.into(), &settings, true, &demand),
            Err("workspace topics belong to the main window"),
        );
        assert!(state
            .set_subscribed("main", topic.into(), &main, true, &demand)
            .is_ok());
    }
    assert!(state
        .set_subscribed("settings", "settings".into(), &settings, true, &demand)
        .is_ok());
}

#[tokio::test]
async fn delayed_open_from_before_reload_cannot_replace_new_page_stream() {
    let state = StateStream::default();
    let demand = Demand::default();
    state.page_started("main", &demand);
    let stale = state.admit_open("main").unwrap();
    let old_token = open(&state, "main", &demand);
    state
        .set_subscribed("main", "git:r".into(), &old_token, true, &demand)
        .unwrap();

    state.page_started("main", &demand);
    assert_eq!(
        demand.changes.take(),
        [("git:r".into(), true), ("git:r".into(), false)]
    );
    let token = open(&state, "main", &demand);
    state
        .set_subscribed("main", "settings".into(), &token, true, &demand)
        .unwrap();

    assert!(state.open(stale, &demand).is_err());
    assert!(state
        .set_subscribed("main", "settings".into(), &old_token, false, &demand)
        .is_err());
    let (status, payload) = poll(&state, "main", decode(&body(&token, 0)).unwrap().1).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
        serde_json::json!({
            "rev": 1, "snapshot": true,
            "frames": [{"topic": "settings", "rev": 1, "kind": "replace", "data": null}]
        })
    );
}

#[test]
fn delayed_open_cannot_create_a_stream_for_a_destroyed_or_recreated_window() {
    let state = StateStream::default();
    let demand = Demand::default();
    state.page_started("main", &demand);
    let stale = state.admit_open("main").unwrap();
    let after_recreation = state.admit_open("main").unwrap();
    state.close("main", &demand);
    assert!(state.open(stale, &demand).is_err());
    assert!(state.admit_open("main").is_err());

    state.page_started("main", &demand);
    let current = open(&state, "main", &demand);
    assert!(state.open(after_recreation, &demand).is_err());
    assert!(matches!(
        check(&state, "main", APP_ORIGIN, &body(&current, 0)),
        Admission::Forward { .. }
    ));
}
