use super::*;
use tauri::http::Method;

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

fn open(state: &StateStream) -> String {
    state.open(state.admit_open("main").unwrap()).unwrap()
}

#[test]
fn admission_checks_origin_token_webview_and_length() {
    let state = StateStream::default();
    state.page_started("main");
    let token = open(&state);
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
    state.page_started("main");
    let token = open(&state);
    let stale = decode(&body(&token, 0)).unwrap().1;
    let opened = open(&state);
    assert!(state
        .set_subscribed("main", "agents".into(), &token, true)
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
fn workspace_topics_are_readable_only_by_main() {
    let state = StateStream::default();
    state.page_started("main");
    state.page_started("settings");
    let main = open(&state);
    let settings = state.open(state.admit_open("settings").unwrap()).unwrap();
    for topic in ["workspace", "space:default", "workspace-diff:1"] {
        assert_eq!(
            state.set_subscribed("settings", topic.into(), &settings, true),
            Err("workspace topics belong to the main window"),
        );
        assert!(state
            .set_subscribed("main", topic.into(), &main, true)
            .is_ok());
    }
    assert!(state
        .set_subscribed("settings", "settings".into(), &settings, true)
        .is_ok());
}

#[tokio::test]
async fn delayed_open_from_before_reload_cannot_replace_new_page_stream() {
    let state = StateStream::default();
    state.page_started("main");
    let stale = state.admit_open("main").unwrap();
    let old_token = open(&state);

    state.page_started("main");
    let token = open(&state);
    state
        .set_subscribed("main", "settings".into(), &token, true)
        .unwrap();

    assert!(state.open(stale).is_err());
    assert!(state
        .set_subscribed("main", "settings".into(), &old_token, false)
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
    state.page_started("main");
    let stale = state.admit_open("main").unwrap();
    let after_recreation = state.admit_open("main").unwrap();
    state.close("main");
    assert!(state.open(stale).is_err());
    assert!(state.admit_open("main").is_err());

    state.page_started("main");
    let current = open(&state);
    assert!(state.open(after_recreation).is_err());
    assert!(matches!(
        check(&state, "main", APP_ORIGIN, &body(&current, 0)),
        Admission::Forward { .. }
    ));
}
