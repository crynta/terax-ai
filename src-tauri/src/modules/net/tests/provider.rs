use super::{
    build_client, profile_redirect, reached_directly, ClientKey, Profile, RedirectDecision,
};
use reqwest::Url;

#[test]
fn credentials_and_request_bodies_stay_on_the_configured_origin() {
    let origin = Url::parse("https://example.test/v1/responses").unwrap();
    for next in [
        "https://example.test:8443/v1",
        "http://example.test/v1",
        "https://8.8.8.8/v1",
        "http://127.0.0.1/v1",
    ] {
        assert_eq!(
            profile_redirect(
                Profile::Provider,
                &Url::parse(next).unwrap(),
                Some(&origin),
                1,
                true
            ),
            RedirectDecision::Stop
        );
    }
    assert_eq!(
        profile_redirect(
            Profile::Provider,
            &origin.join("/new/path").unwrap(),
            Some(&origin),
            1,
            false
        ),
        RedirectDecision::Follow
    );
    assert_eq!(
        profile_redirect(
            Profile::Bedrock,
            &origin.join("/new/path").unwrap(),
            Some(&origin),
            1,
            false
        ),
        RedirectDecision::Stop
    );
}

#[test]
fn a_proxy_never_sees_a_local_model_or_an_address_someone_entered() {
    let direct = |profile, ips: &[&str]| {
        let ips: Vec<_> = ips.iter().map(|ip| ip.parse().unwrap()).collect();
        reached_directly(&ClientKey::new(profile, "example.test", &ips, true))
    };
    assert!(!direct(Profile::Provider, &[]));
    assert!(!direct(Profile::Voice, &[]));
    assert!(!direct(Profile::Stream, &["8.8.8.8"]));
    assert!(direct(Profile::Provider, &["8.8.8.8"]));
    assert!(direct(Profile::Bedrock, &["8.8.8.8"]));
    assert!(direct(Profile::Voice, &["127.0.0.1"]));
    assert!(direct(Profile::Stream, &["192.168.1.4"]));
    assert!(direct(Profile::Ping, &["127.0.0.1"]));
}

#[test]
fn an_entered_address_is_reached_directly_with_an_inactivity_timeout() {
    let client = build_client(&ClientKey::new(
        Profile::Provider,
        "example.test",
        &["127.0.0.1".parse().unwrap()],
        true,
    ))
    .unwrap();
    // reqwest reports configured proxies and timeout modes in Client::Debug.
    let configuration = format!("{client:?}");
    assert!(!configuration.contains("proxies:"));
    assert!(configuration.contains("read_timeout: 120s"));
    assert!(!configuration.contains("TotalTimeout:"));
}
