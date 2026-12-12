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

#[test]
fn only_explicit_missing_response_codes_trigger_history_replay() {
    assert!(previous_response_not_found(
        br#"{"error":{"code":"previous_response_not_found"}}"#
    ));
    assert!(!previous_response_not_found(
        br#"{"error":{"code":"invalid_request","message":"previous_response_not_found"}}"#
    ));
    assert!(!previous_response_not_found(b"previous_response_not_found"));
}
