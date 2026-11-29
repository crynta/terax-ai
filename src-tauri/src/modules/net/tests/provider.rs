use super::{profile_redirect, Profile, RedirectDecision};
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
}
