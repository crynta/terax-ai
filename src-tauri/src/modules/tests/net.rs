use super::*;
use std::net::Ipv4Addr;

#[test]
fn metadata_ips_classified_as_blocked() {
    // AWS / Google / Azure all share the IPv4 169.254.169.254 link-local.
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))),
        IpKind::BlockedMetadata
    );
    // AWS IPv6 metadata
    assert_eq!(
        ip_kind("fd00:ec2::254".parse().unwrap()),
        IpKind::BlockedMetadata
    );
    // Any link-local IPv4 (169.254/16) — same network range, still blocked.
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))),
        IpKind::BlockedMetadata
    );
    // IPv6 link-local fe80::/10
    assert_eq!(ip_kind("fe80::1".parse().unwrap()), IpKind::BlockedMetadata);
}

#[test]
fn private_ips_classified_correctly() {
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))),
        IpKind::Private
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))),
        IpKind::Private
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
        IpKind::Private
    );
    // CGNAT 100.64/10
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))),
        IpKind::Private
    );
}

#[test]
fn loopback_classified_as_loopback() {
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))),
        IpKind::Loopback
    );
    assert_eq!(ip_kind("::1".parse().unwrap()), IpKind::Loopback);
}

#[test]
fn public_ips_classified_as_public() {
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))),
        IpKind::Public
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))),
        IpKind::Public
    );
}

#[test]
fn validate_url_blocks_userinfo_and_metadata_hostnames() {
    // URLs with userinfo can confuse browsers / leak creds in redirects.
    assert!(validate_url("http://user:pass@example.com/", true).is_err());
    // Cloud metadata-by-name.
    assert!(validate_url("http://metadata.google.internal/", true).is_err());
    assert!(validate_url("http://metadata/", true).is_err());
    assert!(validate_url("http://metadata.azure.com/", true).is_err());
}

#[test]
fn validate_url_rejects_non_http_schemes() {
    assert!(validate_url("ftp://example.com/", true).is_err());
    assert!(validate_url("file:///etc/passwd", true).is_err());
    assert!(validate_url("javascript:alert(1)", true).is_err());
}

#[test]
fn sanitize_headers_blocks_crlf_injection() {
    let mut h = HashMap::new();
    h.insert("X-Foo".to_string(), "bar\r\nX-Evil: yes".to_string());
    assert!(sanitize_headers(Some(h)).is_err());
}

#[test]
fn sanitize_headers_blocks_hop_by_hop_headers() {
    for hop in [
        "host",
        "content-length",
        "connection",
        "proxy-authorization",
    ] {
        let mut h = HashMap::new();
        h.insert(hop.to_string(), "value".to_string());
        assert!(
            sanitize_headers(Some(h)).is_err(),
            "expected {hop} to be rejected"
        );
    }
}

#[test]
fn special_ipv4_ranges_do_not_classify_as_public() {
    assert_eq!(ip_kind(IpAddr::V4(Ipv4Addr::UNSPECIFIED)), IpKind::Loopback);
    assert_eq!(ip_kind(IpAddr::V4(Ipv4Addr::BROADCAST)), IpKind::Loopback);
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1))),
        IpKind::Loopback
    );
}

#[test]
fn private_range_boundaries_hold_on_ipv4() {
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(172, 31, 255, 255))),
        IpKind::Private
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1))),
        IpKind::Public
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(100, 127, 255, 255))),
        IpKind::Private
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1))),
        IpKind::Public
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1))),
        IpKind::Private
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(198, 19, 255, 255))),
        IpKind::Private
    );
    assert_eq!(
        ip_kind(IpAddr::V4(Ipv4Addr::new(198, 20, 0, 1))),
        IpKind::Public
    );
}

#[test]
fn ipv6_unique_local_and_multicast_are_not_public() {
    assert_eq!(ip_kind("fd12:3456::1".parse().unwrap()), IpKind::Private);
    assert_eq!(ip_kind("fc00::1".parse().unwrap()), IpKind::Private);
    assert_eq!(ip_kind("ff02::1".parse().unwrap()), IpKind::Loopback);
    assert_eq!(ip_kind("::".parse().unwrap()), IpKind::Loopback);
    assert_eq!(ip_kind("2606:4700::1111".parse().unwrap()), IpKind::Public);
}

#[test]
fn blocked_host_name_match_is_case_insensitive_and_exact() {
    assert!(is_blocked_host_name("METADATA.google.internal"));
    assert!(!is_blocked_host_name("metadata.evil.internal"));
    assert!(!is_blocked_host_name("my-metadata"));
}

#[test]
fn validate_url_requires_a_host() {
    // A URL that parses but carries no host must not slip through.
    assert!(validate_url("http://", true).is_err());
}

#[test]
fn request_bodies_become_shared_bytes_and_empty_means_no_body() {
    let out = request_body(&InvokeBody::Raw(b"{\"a\":1}".to_vec()))
        .unwrap()
        .unwrap();
    assert_eq!(&out[..], b"{\"a\":1}");
    assert_eq!(request_body(&InvokeBody::Raw(vec![])), Ok(None));
    let fallback = request_body(&InvokeBody::Json(serde_json::json!([104, 105]))).unwrap();
    assert_eq!(fallback.as_deref(), Some(&b"hi"[..]));
    assert_eq!(
        request_body(&InvokeBody::Json(serde_json::json!(null))),
        Ok(None)
    );
    assert!(request_body(&InvokeBody::Json(serde_json::json!("nope"))).is_err());
}

#[test]
fn ipv6_literal_hosts_resolve_without_dns() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (kind, ips) = rt.block_on(resolve_and_classify("[::1]")).unwrap();
    assert_eq!(kind, IpKind::Loopback);
    assert_eq!(ips, vec!["::1".parse::<IpAddr>().unwrap()]);
    let (kind, _) = rt
        .block_on(resolve_and_classify("[2606:4700::1111]"))
        .unwrap();
    assert_eq!(kind, IpKind::Public);
}

#[test]
fn embedded_ipv4_literals_cannot_smuggle_internal_hosts_past_the_guard() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for (host, kind) in [
        ("[::ffff:127.0.0.1]", IpKind::Loopback),
        ("[::ffff:169.254.169.254]", IpKind::BlockedMetadata),
        ("[::ffff:10.0.0.1]", IpKind::Private),
        ("[64:ff9b::7f00:1]", IpKind::Loopback),
        ("[2002:7f00:1::]", IpKind::Loopback),
        ("[::127.0.0.1]", IpKind::Loopback),
    ] {
        let (found, _) = rt.block_on(resolve_and_classify(host)).unwrap();
        assert_eq!(found, kind, "{host}");
        let refused = rt.block_on(classify_and_collect_safe_ips(host, false));
        assert!(refused.is_err(), "{host} must need explicit opt-in");
        let opted_in = rt.block_on(classify_and_collect_safe_ips(host, true));
        assert_eq!(
            opted_in.is_err(),
            kind == IpKind::BlockedMetadata,
            "{host}: metadata stays blocked even with opt-in"
        );
    }
    let (kind, _) = rt
        .block_on(resolve_and_classify("[::ffff:8.8.8.8]"))
        .unwrap();
    assert_eq!(kind, IpKind::Public);
}

mod flow {
    use super::*;
    use crate::modules::net::stream::{AiStreamState, CHUNK_BYTES};
    use std::sync::mpsc;

    type Chunks = std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<Bytes, String>>>>;

    fn ready(parts: Vec<Result<Bytes, String>>) -> Chunks {
        Box::pin(futures_util::stream::iter(parts))
    }

    fn run_pump(
        chunks: Chunks,
    ) -> (
        tokio::task::JoinHandle<Result<(), String>>,
        mpsc::Receiver<Vec<u8>>,
        AiStreamState,
    ) {
        let state = AiStreamState::default();
        let (lease, _) = state.start("w", "r").unwrap();
        let (tx, rx) = mpsc::channel();
        let task = tokio::task::spawn_local(async move {
            let result = pump(chunks, &lease.control.clone(), move |packet| {
                tx.send(packet).map_err(|e| e.to_string())
            })
            .await;
            drop(lease);
            result
        });
        (task, rx, state)
    }

    async fn local<F: std::future::Future>(future: F) -> F::Output {
        tokio::task::LocalSet::new().run_until(future).await
    }

    #[tokio::test]
    async fn many_small_ready_chunks_become_one_packet() {
        local(async {
            let parts = (0..50)
                .map(|_| Ok(Bytes::from(vec![b'x'; 100])))
                .collect::<Vec<_>>();
            let (task, rx, _state) = run_pump(ready(parts));
            task.await.unwrap().unwrap();
            let packets: Vec<_> = rx.try_iter().collect();
            assert_eq!(packets.len(), 1);
            assert_eq!(packets[0][0], 1);
            assert_eq!(packets[0].len(), 1 + 5000);
        })
        .await;
    }

    #[tokio::test]
    async fn bodies_larger_than_the_window_flow_as_acknowledgments_arrive() {
        local(async {
            let total = 300 * 1024;
            let (task, rx, state) = run_pump(ready(vec![Ok(Bytes::from(vec![9u8; total]))]));
            let mut received = 0usize;
            let mut largest = 0usize;
            while received < total {
                tokio::task::yield_now().await;
                while let Ok(packet) = rx.try_recv() {
                    largest = largest.max(packet.len() - 1);
                    received += packet.len() - 1;
                    state.acknowledge("w", "r", received as u64).unwrap();
                }
            }
            task.await.unwrap().unwrap();
            assert_eq!(received, total);
            assert_eq!(largest, CHUNK_BYTES);
        })
        .await;
    }

    #[tokio::test]
    async fn a_full_window_stalls_the_pump_until_the_consumer_acknowledges() {
        local(async {
            let (task, rx, state) = run_pump(ready(vec![Ok(Bytes::from(vec![1u8; 192 * 1024]))]));
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            let first: Vec<_> = rx.try_iter().collect();
            assert_eq!(first.len(), 2, "only two 64 KiB packets fit in the window");
            assert!(!task.is_finished());
            state.acknowledge("w", "r", (64 * 1024) as u64).unwrap();
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            assert_eq!(rx.try_iter().count(), 1);
            task.await.unwrap().unwrap();
        })
        .await;
    }

    #[tokio::test]
    async fn network_data_arriving_while_blocked_is_coalesced_into_the_next_packet() {
        local(async {
            let (net_tx, net_rx) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
            let chunks: Chunks =
                Box::pin(futures_util::stream::unfold(net_rx, |mut rx| async move {
                    rx.recv().await.map(|b| (Ok::<_, String>(b), rx))
                }));
            let (task, rx, state) = run_pump(chunks);
            net_tx.send(Bytes::from(vec![0u8; 128 * 1024])).unwrap();
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            assert_eq!(rx.try_iter().count(), 2);
            for _ in 0..40 {
                net_tx.send(Bytes::from_static(b"tiny")).unwrap();
                tokio::task::yield_now().await;
            }
            assert_eq!(rx.try_iter().count(), 0, "window still full");
            state.acknowledge("w", "r", (64 * 1024) as u64).unwrap();
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            let next: Vec<_> = rx.try_iter().collect();
            assert_eq!(next.len(), 1);
            assert_eq!(next[0].len(), 1 + 160, "forty tiny chunks, one packet");
            drop(net_tx);
            state.acknowledge("w", "r", (128 * 1024) as u64).unwrap();
            task.await.unwrap().unwrap();
        })
        .await;
    }

    #[tokio::test]
    async fn a_network_error_still_delivers_what_arrived_before_it() {
        local(async {
            let (task, rx, _state) = run_pump(ready(vec![
                Ok(Bytes::from_static(b"data: [DONE]\n\n")),
                Err("connection reset".into()),
            ]));
            assert_eq!(task.await.unwrap(), Err("connection reset".to_string()));
            let packets: Vec<_> = rx.try_iter().collect();
            assert_eq!(packets.len(), 1);
            assert_eq!(&packets[0][1..], b"data: [DONE]\n\n");
        })
        .await;
    }
}

#[tokio::test]
async fn ping_models_sends_bearer_auth_and_returns_status() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut headers = Vec::new();
        for status in ["200 OK", "401 Unauthorized", "403 Forbidden"] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            headers.push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
        headers
    });

    let base_url = format!("http://{addr}/v1");
    assert_eq!(
        ping_models(&base_url, Some("  secret-token  ")).await.unwrap(),
        200
    );
    assert_eq!(ping_models(&base_url, None).await.unwrap(), 401);
    assert_eq!(ping_models(&base_url, Some("   ")).await.unwrap(), 403);

    let requests = server.await.unwrap();
    let lower0 = requests[0].to_ascii_lowercase();
    assert!(lower0.starts_with("get /v1/models "));
    assert!(lower0.contains("authorization: bearer secret-token\r\n"));
    assert!(!requests[1].to_ascii_lowercase().contains("authorization:"));
    assert!(!requests[2].to_ascii_lowercase().contains("authorization:"));
}
