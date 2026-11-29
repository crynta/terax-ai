use crate::modules::stream_admission;

pub(super) use stream_admission::{AllowedOrigins, Incoming, StreamTokens};

use super::hub::Endpoint;
use super::wire::{decode_request, StreamRequest, MAX_REQUEST_LEN};

pub(super) type Admission = stream_admission::Admission<Endpoint, StreamRequest>;

pub(super) fn admit(
    origins: &AllowedOrigins,
    tokens: &StreamTokens,
    incoming: &Incoming<'_>,
) -> Admission {
    stream_admission::admit(
        origins,
        tokens,
        incoming,
        |path| match path {
            "/poll" => Some(Endpoint::Poll),
            "/ack" => Some(Endpoint::Ack),
            _ => None,
        },
        |body| {
            decode_request(body)
                .map(|request| (request.token, request))
                .map_err(|error| error.message())
        },
        MAX_REQUEST_LEN,
        "unknown terax-pty endpoint",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::pty::wire::{encode_request, Ack, MAX_ACKS_PER_REQUEST};
    use crate::modules::stream_admission::ct_eq;
    use std::sync::Arc;
    use tauri::http::{Method, StatusCode};
    use tauri::Url;

    fn origins() -> AllowedOrigins {
        AllowedOrigins::for_app(None, false, false)
    }

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    fn tokens(token: u64) -> StreamTokens {
        let tokens = StreamTokens::default();
        tokens.publish(&Arc::from("main"), token);
        tokens
    }

    fn incoming<'a>(
        method: &'a Method,
        path: &'a str,
        origin: Option<&'a [u8]>,
        body: &'a [u8],
    ) -> Incoming<'a> {
        Incoming {
            label: "main",
            method,
            path,
            origin,
            body,
        }
    }

    fn rejected(admission: Admission) -> (StatusCode, Option<Arc<str>>) {
        match admission {
            Admission::Reject { status, origin, .. } => (status, origin),
            other => panic!("expected a rejection, got {other:?}"),
        }
    }

    #[test]
    fn allowed_origins_follow_how_tauri_serves_the_page() {
        assert_eq!(origins().origins, [Arc::<str>::from("tauri://localhost")]);
        let windows = AllowedOrigins::for_app(None, false, true);
        assert_eq!(
            windows.origins,
            [
                Arc::<str>::from("http://tauri.localhost"),
                Arc::<str>::from("https://tauri.localhost")
            ]
        );
        let dev_url = url("http://localhost:1420/some/path?x=1");
        for windows in [false, true] {
            let dev = AllowedOrigins::for_app(Some(&dev_url), true, windows);
            assert_eq!(dev.origins, [Arc::<str>::from("http://localhost:1420")]);
        }
        // A configured dev URL means nothing to a production build.
        assert_eq!(
            AllowedOrigins::for_app(Some(&dev_url), false, false),
            origins()
        );
        let bare = url("https://dev.example");
        assert_eq!(
            AllowedOrigins::for_app(Some(&bare), true, false).origins,
            [Arc::<str>::from("https://dev.example")]
        );
    }

    #[test]
    fn only_an_exact_allowed_origin_is_echoed() {
        let allowed = origins();
        assert_eq!(
            allowed.check(Some(b"tauri://localhost")).as_deref(),
            Some("tauri://localhost")
        );
        for foreign in [
            &b"null"[..],
            b"https://evil.example",
            b"http://localhost:1420",
            b"tauri://localhost.evil.example",
            b"tauri://localhost/",
            b"TAURI://LOCALHOST",
            b"",
            b"*",
        ] {
            assert_eq!(allowed.check(Some(foreign)), None, "{foreign:?}");
        }
        // No Origin header: not a cross-origin browser request.
        assert_eq!(allowed.check(None).as_deref(), Some("tauri://localhost"));
    }

    #[test]
    fn tokens_authorize_only_their_own_webview_and_can_be_revoked() {
        let tokens = StreamTokens::default();
        tokens.publish(&Arc::from("main"), 0xAB);
        assert!(tokens.authorizes("main", 0xAB));
        assert!(!tokens.authorizes("main", 0xAC));
        assert!(!tokens.authorizes("main", 0));
        assert!(!tokens.authorizes("settings", 0xAB));
        tokens.publish(&Arc::from("main"), 0xCD);
        assert!(!tokens.authorizes("main", 0xAB));
        assert!(tokens.authorizes("main", 0xCD));
        tokens.revoke("main");
        assert!(!tokens.authorizes("main", 0xCD));
        assert!(!tokens.authorizes("never-opened", 0));
    }

    #[test]
    fn constant_time_equality_agrees_with_equality() {
        for (a, b) in [
            (0, 0),
            (1, 1),
            (u64::MAX, u64::MAX),
            (0, 1),
            (1, 0),
            (1 << 63, 0),
            (0, 1 << 63),
            (u64::MAX, u64::MAX - 1),
        ] {
            assert_eq!(ct_eq(a, b), a == b, "{a} {b}");
        }
    }

    #[test]
    fn a_valid_request_is_forwarded_naming_the_app_origin() {
        let body = encode_request(7, &[Ack { id: 3, bytes: 9 }]);
        for endpoint in ["/poll", "/ack"] {
            let admission = admit(
                &origins(),
                &tokens(7),
                &incoming(&Method::POST, endpoint, Some(b"tauri://localhost"), &body),
            );
            let Admission::Forward {
                request, origin, ..
            } = admission
            else {
                panic!("not forwarded: {admission:?}");
            };
            assert_eq!(request.token, 7);
            assert_eq!(&*origin, "tauri://localhost");
        }
        let without_origin = admit(
            &origins(),
            &tokens(7),
            &incoming(&Method::POST, "/poll", None, &body),
        );
        assert!(matches!(without_origin, Admission::Forward { .. }));
    }

    #[test]
    fn a_foreign_origin_is_refused_even_with_a_valid_token_and_names_no_origin() {
        let body = encode_request(7, &[]);
        for origin in [
            &b"https://evil.example"[..],
            b"null",
            b"http://localhost:1420",
        ] {
            for method in [Method::POST, Method::OPTIONS] {
                let admission = admit(
                    &origins(),
                    &tokens(7),
                    &incoming(&method, "/poll", Some(origin), &body),
                );
                assert_eq!(
                    rejected(admission),
                    (StatusCode::FORBIDDEN, None),
                    "{origin:?}"
                );
            }
        }
    }

    #[test]
    fn a_wrong_or_missing_token_is_forbidden_before_the_hub_is_involved() {
        let wrong = encode_request(8, &[Ack { id: 1, bytes: 1 }]);
        let admission = admit(
            &origins(),
            &tokens(7),
            &incoming(&Method::POST, "/ack", Some(b"tauri://localhost"), &wrong),
        );
        let (status, origin) = rejected(admission);
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(origin.as_deref(), Some("tauri://localhost"));
        let none = StreamTokens::default();
        let admission = admit(
            &origins(),
            &none,
            &incoming(&Method::POST, "/poll", None, &encode_request(7, &[])),
        );
        assert_eq!(rejected(admission).0, StatusCode::FORBIDDEN);
        let other_webview = Incoming {
            label: "settings",
            ..incoming(&Method::POST, "/poll", None, &wrong)
        };
        assert_eq!(
            rejected(admit(&origins(), &tokens(8), &other_webview)).0,
            StatusCode::FORBIDDEN
        );
    }

    #[test]
    fn oversized_bodies_are_refused_without_being_decoded() {
        let at_limit = encode_request(7, &vec![Ack { id: 1, bytes: 1 }; MAX_ACKS_PER_REQUEST]);
        assert_eq!(at_limit.len(), MAX_REQUEST_LEN);
        assert!(matches!(
            admit(
                &origins(),
                &tokens(7),
                &incoming(&Method::POST, "/poll", None, &at_limit)
            ),
            Admission::Forward { .. }
        ));
        let mut over = at_limit.clone();
        over.push(0);
        assert_eq!(
            rejected(admit(
                &origins(),
                &tokens(7),
                &incoming(&Method::POST, "/poll", None, &over)
            ))
            .0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        let huge = vec![0u8; 8 * 1024 * 1024];
        assert_eq!(
            rejected(admit(
                &origins(),
                &tokens(7),
                &incoming(&Method::POST, "/ack", None, &huge)
            ))
            .0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[test]
    fn malformed_bodies_are_bad_requests() {
        let good = encode_request(7, &[Ack { id: 1, bytes: 2 }]);
        for body in [
            Vec::new(),
            good[..11].to_vec(),
            good[..good.len() - 1].to_vec(),
            [good.clone(), vec![0]].concat(),
        ] {
            let admission = admit(
                &origins(),
                &tokens(7),
                &incoming(&Method::POST, "/poll", None, &body),
            );
            assert_eq!(rejected(admission).0, StatusCode::BAD_REQUEST, "{body:?}");
        }
    }

    #[test]
    fn routes_and_preflights() {
        let body = encode_request(7, &[]);
        let status = |method: &Method, path, origin| {
            rejected(admit(
                &origins(),
                &tokens(7),
                &incoming(method, path, origin, &body),
            ))
            .0
        };
        assert_eq!(
            status(&Method::GET, "/poll", None),
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            status(&Method::PUT, "/ack", None),
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            status(&Method::POST, "/poll/extra", None),
            StatusCode::NOT_FOUND
        );
        assert_eq!(status(&Method::POST, "", None), StatusCode::NOT_FOUND);
        assert_eq!(status(&Method::GET, "/other", None), StatusCode::NOT_FOUND);
        // Route errors are readable by the app's own page, and only by it.
        let (_, named) = rejected(admit(
            &origins(),
            &tokens(7),
            &incoming(&Method::GET, "/poll", Some(b"tauri://localhost"), &body),
        ));
        assert_eq!(named.as_deref(), Some("tauri://localhost"));
        for path in ["/poll", "/nope"] {
            for method in [Method::GET, Method::POST, Method::DELETE] {
                let admission = admit(
                    &origins(),
                    &tokens(7),
                    &incoming(&method, path, Some(b"https://evil.example"), &body),
                );
                assert_eq!(
                    rejected(admission),
                    (StatusCode::FORBIDDEN, None),
                    "{method} {path}"
                );
            }
        }
        for path in ["/poll", "/anything"] {
            let admission = admit(
                &origins(),
                &tokens(7),
                &incoming(&Method::OPTIONS, path, Some(b"tauri://localhost"), &[]),
            );
            assert_eq!(
                admission,
                Admission::Preflight {
                    origin: Arc::from("tauri://localhost")
                }
            );
        }
    }
}
