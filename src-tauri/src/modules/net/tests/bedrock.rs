use super::*;
use std::fs;

const URL: &str = "https://bedrock-runtime.us-west-2.amazonaws.com/openai/v1/chat/completions";

#[test]
fn signing_is_limited_to_the_exact_regional_runtime_request() {
    let mut request = HttpRequest {
        url: URL.into(),
        headers: [
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ]
        .into(),
        body: serde_json::json!({}),
        allow_private: false,
        bedrock: Some(BedrockProfile {
            profile: "work".into(),
            region: "us-west-2".into(),
        }),
    };
    validate(&request).unwrap();
    for url in [
        format!("{URL}?other"),
        format!("{URL}/"),
        URL.replace("https:", "http:"),
        URL.replace(".com/", ".com.example.test/"),
        URL.replace("us-west-2", "us-east-1"),
    ] {
        request.url = url;
        assert!(validate(&request).is_err());
    }
    request.url = URL.into();
    request.allow_private = true;
    assert!(validate(&request).is_err());
    request.allow_private = false;
    request
        .headers
        .insert("authorization".into(), "Bearer stale".into());
    assert!(validate(&request).is_err());
    for region in [
        "",
        "cn-north-1",
        "us-gov-west-1",
        "us-east-1:443",
        "us-east-1.example.test/",
    ] {
        let aws = BedrockProfile {
            profile: "work".into(),
            region: region.into(),
        };
        assert!(aws.base_url().is_err());
    }
}

#[tokio::test]
async fn profile_is_named_refreshed_and_signed_over_the_final_body() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    fs::write(dir.join("config"), "[default]\naws_access_key_id=OTHER\naws_secret_access_key=other\n[profile work]\nregion=us-east-1\naws_access_key_id=FIRST\naws_secret_access_key=secret").unwrap();
    assert!(credentials(dir, "missing").await.is_err());
    let first = credentials(dir, "work").await.unwrap();
    assert_eq!(first.access_key_id(), "FIRST");
    assert!(first.session_token().is_none());
    fs::write(
        dir.join("credentials"),
        "[work]\naws_access_key_id=SECOND\naws_secret_access_key=fresh\naws_session_token=session",
    )
    .unwrap();
    let keys = credentials(dir, "work").await.unwrap();
    let sign = |body| {
        signed_headers(keys.clone(), "us-west-2", URL, body, SystemTime::UNIX_EPOCH).unwrap()
    };
    let headers = sign(br#"{"max_completion_tokens":42}"#);
    let auth = &headers["authorization"];
    assert!(auth
        .to_str()
        .unwrap()
        .contains("SECOND/19700101/us-west-2/bedrock/aws4_request"));
    assert_ne!(
        auth,
        &sign(br#"{"max_completion_tokens":12}"#)["authorization"]
    );
    assert_eq!(headers["x-amz-security-token"], "session");
    assert!(auth.is_sensitive() && headers["x-amz-security-token"].is_sensitive());
}

#[tokio::test]
async fn unsupported_profile_sources_never_fall_back_to_static_keys() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        "role_arn",
        "sso_session",
        "credential_process",
        "web_identity_token_file",
        "login_session",
    ] {
        fs::write(dir.path().join("config"), format!("[profile work]\n{source}=untrusted\naws_access_key_id=OTHER\naws_secret_access_key=secret")).unwrap();
        let error = credentials(dir.path(), "work").await.unwrap_err();
        assert!(error.message.contains("unsupported"));
        assert!(!error.message.contains("untrusted"));
    }
}
