use super::*;

#[tokio::test]
async fn retries_resolver_failures_only_before_validated_requests() {
    assert!(dns_failure(std::io::ErrorKind::TimedOut.into()).retryable);
    assert!(!dns_failure(std::io::ErrorKind::NotFound.into()).retryable);
    for (url, headers) in [
        ("file:///test", None),
        ("http://127.0.0.1:8080", None),
        ("http://metadata.google.internal", None),
        (
            "https://example.test",
            Some(HashMap::from([("host".into(), "other.test".into())])),
        ),
    ] {
        let error = guarded_request(Profile::Provider, url, "POST", false, headers, None)
            .await
            .unwrap_err();
        assert!(!error.retryable);
    }
}

#[tokio::test]
async fn bedrock_does_not_relay_aws_authentication_details() {
    let response =
        || tauri::http::Response::new(r#"{"message":"x-amz-security-token: example"}"#).into();
    assert!(error_body(Profile::Bedrock, response()).await.is_null());
    assert!(error_body(Profile::Provider, response()).await["message"].is_string());
}

#[test]
fn only_explicit_missing_response_codes_trigger_history_replay() {
    use serde_json::json;
    assert!(previous_response_not_found(
        &json!({"error": {"code": "previous_response_not_found"}})
    ));
    assert!(!previous_response_not_found(
        &json!({"error": {"code": "invalid_request", "message": "previous_response_not_found"}})
    ));
    assert!(!previous_response_not_found(&json!(
        "previous_response_not_found"
    )));
}

#[test]
fn a_provider_error_says_what_went_wrong_and_never_shows_the_key() {
    use serde_json::json;
    let message = |body| provider_message(&body, &["sk-secret".into(), String::new()]);
    let text = "The model does not exist";
    for body in [
        json!({"error": {"message": text}}),
        json!([{"error": {"message": text}}]),
        json!({"error": text}),
        json!({"message": text}),
        json!({"detail": text}),
    ] {
        assert_eq!(message(body).as_deref(), Some(text));
    }
    assert_eq!(
        message(json!({"error": {"message": "Wrong key:\n sk-\u{7}secret\u{7} "}})).as_deref(),
        Some("Wrong key: [key]")
    );
    assert_eq!(
        message(json!({"error": {"message": "é".repeat(400)}}))
            .unwrap()
            .chars()
            .count(),
        301
    );
    for body in [
        json!(null),
        json!({"error": {"message": " "}}),
        json!({"detail": []}),
    ] {
        assert_eq!(message(body), None);
    }
}

#[tokio::test]
async fn a_built_in_provider_needs_no_lookup_of_its_own() {
    for (profile, url) in [
        (Profile::Provider, "https://api.anthropic.com/v1/messages"),
        (
            Profile::Voice,
            "https://api.openai.com/v1/audio/transcriptions",
        ),
    ] {
        assert!(guarded_request(profile, url, "POST", false, None, None)
            .await
            .is_ok());
    }
}

#[test]
fn only_opencode_gets_a_session_name() {
    let first = opencode_session("https://opencode.ai/zen/go/v1/chat/completions").unwrap();
    assert_eq!(first.0, "x-opencode-session");
    assert_eq!(opencode_session("https://opencode.ai/zen/v1"), Some(first));
    for url in [
        "http://opencode.ai/",
        "https://opencode.ai.example.test/",
        "nope",
    ] {
        assert_eq!(opencode_session(url), None);
    }
}
