use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn key(host: &str, ips: &[&str], allow_private: bool) -> ClientKey {
    let ips: Vec<IpAddr> = ips.iter().map(|s| ip(s)).collect();
    ClientKey::new(Profile::Stream, host, &ips, allow_private)
}

#[test]
fn identical_destinations_share_a_client_and_count_one_build() {
    let mut cache = ClientCache::<u32>::default();
    let now = Instant::now();
    let mut builds = 0;
    for _ in 0..3 {
        let got = cache
            .get_or_insert_with(key("api.example.com", &["1.1.1.1"], false), now, || {
                builds += 1;
                Ok(7)
            })
            .unwrap();
        assert_eq!(got, 7);
    }
    assert_eq!(builds, 1);
    assert_eq!(cache.len(), 1);
}

#[test]
fn pinned_addresses_are_part_of_the_key_so_rebinding_cannot_reuse_a_client() {
    let a = key("api.example.com", &["1.1.1.1"], false);
    let rebound = key("api.example.com", &["169.254.169.254"], false);
    assert_ne!(a, rebound);
    let mut cache = ClientCache::<u32>::default();
    let now = Instant::now();
    let first = cache.get_or_insert_with(a, now, || Ok(1)).unwrap();
    let second = cache.get_or_insert_with(rebound, now, || Ok(2)).unwrap();
    assert_eq!((first, second), (1, 2));
}

#[test]
fn address_order_and_host_case_do_not_split_the_cache() {
    assert_eq!(
        key("API.Example.com", &["1.1.1.1", "8.8.8.8"], false),
        key("api.example.com", &["8.8.8.8", "1.1.1.1", "1.1.1.1"], false)
    );
}

#[test]
fn private_opt_in_and_profile_are_part_of_the_key() {
    assert_ne!(
        key("localhost", &["127.0.0.1"], true),
        key("localhost", &["127.0.0.1"], false)
    );
    let ips = [ip("127.0.0.1")];
    assert_ne!(
        ClientKey::new(Profile::Stream, "localhost", &ips, true),
        ClientKey::new(Profile::Ping, "localhost", &ips, true)
    );
}

#[test]
fn idle_clients_expire() {
    let mut cache = ClientCache::<u32>::default();
    let now = Instant::now();
    let k = key("a.example.com", &["1.1.1.1"], false);
    cache.get_or_insert_with(k.clone(), now, || Ok(1)).unwrap();
    let reused = cache
        .get_or_insert_with(k.clone(), now + IDLE_TTL - Duration::from_secs(1), || Ok(2))
        .unwrap();
    assert_eq!(reused, 1);
    let rebuilt = cache
        .get_or_insert_with(
            k,
            now + IDLE_TTL - Duration::from_secs(1) + IDLE_TTL + Duration::from_secs(1),
            || Ok(3),
        )
        .unwrap();
    assert_eq!(
        rebuilt, 3,
        "use refreshes the TTL; a full idle period expires it"
    );
}

#[test]
fn the_cache_is_bounded_and_evicts_the_least_recently_used() {
    let mut cache = ClientCache::<usize>::default();
    let now = Instant::now();
    for i in 0..(MAX_CLIENTS + 3) {
        let k = key(&format!("h{i}.example.com"), &["1.1.1.1"], false);
        cache
            .get_or_insert_with(k, now + Duration::from_secs(i as u64), || Ok(i))
            .unwrap();
    }
    assert_eq!(cache.len(), MAX_CLIENTS);
    let oldest = key("h0.example.com", &["1.1.1.1"], false);
    let mut rebuilt = false;
    cache
        .get_or_insert_with(oldest, now + Duration::from_secs(20), || {
            rebuilt = true;
            Ok(0)
        })
        .unwrap();
    assert!(rebuilt, "the oldest entry was evicted");
}

#[test]
fn a_failed_build_is_not_cached() {
    let mut cache = ClientCache::<u32>::default();
    let now = Instant::now();
    let k = key("a.example.com", &["1.1.1.1"], false);
    assert!(cache
        .get_or_insert_with(k.clone(), now, || Err("boom".into()))
        .is_err());
    assert!(cache.is_empty());
    assert_eq!(cache.get_or_insert_with(k, now, || Ok(5)).unwrap(), 5);
}

fn url(s: &str) -> reqwest::Url {
    reqwest::Url::parse(s).unwrap()
}

#[test]
fn dns_redirects_stay_on_the_pinned_host_even_with_private_access() {
    let from = url("https://api.example.com/v1");
    let same = url("https://api.example.com/v2");
    let other = url("https://evil.example.net/");
    assert_eq!(
        redirect_decision(&same, Some(&from), 1, false),
        RedirectDecision::Follow
    );
    assert_eq!(
        redirect_decision(&other, Some(&from), 1, false),
        RedirectDecision::Stop
    );
    assert_eq!(
        redirect_decision(&other, Some(&from), 1, true),
        RedirectDecision::Stop
    );
}

#[test]
fn local_dns_redirects_keep_the_pinned_destination() {
    let from = url("http://models.internal:11434/v1");
    let same = url("http://models.internal:11434/v2");
    assert_eq!(
        redirect_decision(&same, Some(&from), 1, true),
        RedirectDecision::Follow
    );
    // An unchecked hostname must never reach the default resolver, even
    // when it looks benign: it could resolve to a metadata address.
    let other = url("http://model-redirect.example/v2");
    assert_eq!(
        redirect_decision(&other, Some(&from), 1, true),
        RedirectDecision::Stop
    );
    assert_eq!(
        redirect_decision(&same, None, 0, true),
        RedirectDecision::Stop
    );
}

#[test]
fn redirects_never_reach_metadata_or_unsafe_schemes_or_userinfo() {
    let from = url("http://localhost:11434/");
    for target in [
        "http://169.254.169.254/latest",
        "http://[fe80::1]/",
        "http://metadata.google.internal/",
        "ftp://example.com/",
        "https://user:pw@example.com/",
    ] {
        assert_eq!(
            redirect_decision(&url(target), Some(&from), 1, true),
            RedirectDecision::Stop,
            "{target}"
        );
    }
}

#[test]
fn ipv6_literal_redirects_are_classified_not_mistaken_for_hostnames() {
    let from = url("https://api.example.com/");
    assert_eq!(
        redirect_decision(&url("http://[::1]:8080/"), Some(&from), 1, false),
        RedirectDecision::Stop
    );
    assert_eq!(
        redirect_decision(&url("http://[::1]:8080/"), Some(&from), 1, true),
        RedirectDecision::Follow
    );
    assert_eq!(
        redirect_decision(&url("https://[2606:4700::1111]/"), Some(&from), 1, false),
        RedirectDecision::Follow,
        "public IP literals are allowed; only the address class matters"
    );
}

#[test]
fn redirects_to_internal_addresses_hidden_in_ipv6_are_stopped() {
    let from = url("https://api.example.com/");
    for target in [
        "http://[::ffff:127.0.0.1]/",
        "http://[::ffff:10.0.0.1]/",
        "http://[::ffff:192.168.0.1]/",
        "http://[::ffff:169.254.169.254]/latest/meta-data",
        "http://[::127.0.0.1]/",
        "http://[64:ff9b::7f00:1]/",
        "http://[2002:7f00:1::]/",
        "http://[fe80::1]/",
        "http://[fc00::1]/",
        "http://[fd12:3456::1]/",
        "http://[fec0::1]/",
        "http://[ff02::1]/",
        "http://[::]/",
    ] {
        assert_eq!(
            redirect_decision(&url(target), Some(&from), 1, false),
            RedirectDecision::Stop,
            "{target}"
        );
    }
    for target in [
        "http://[::ffff:169.254.169.254]/",
        "http://[64:ff9b::a9fe:a9fe]/",
        "http://[2002:a9fe:a9fe::]/",
        "http://[fe80::1]/",
    ] {
        assert_eq!(
            redirect_decision(&url(target), Some(&from), 1, true),
            RedirectDecision::Stop,
            "{target} is metadata even with private access"
        );
    }
    for target in [
        "http://[::ffff:127.0.0.1]:11434/",
        "http://[::ffff:10.0.0.1]/",
    ] {
        assert_eq!(
            redirect_decision(&url(target), Some(&from), 1, true),
            RedirectDecision::Follow,
            "{target}"
        );
    }
    assert_eq!(
        redirect_decision(&url("https://[::ffff:8.8.8.8]/"), Some(&from), 1, false),
        RedirectDecision::Follow
    );
}

#[test]
fn redirect_chains_are_bounded() {
    let u = url("https://api.example.com/");
    assert_eq!(
        redirect_decision(&u, Some(&u), 10, false),
        RedirectDecision::Follow
    );
    assert_eq!(
        redirect_decision(&u, Some(&u), 11, false),
        RedirectDecision::TooMany
    );
}

#[test]
fn real_clients_build_with_http2_and_pinned_resolution() {
    let k = key(
        "api.example.com",
        &["93.184.216.34", "2606:2800:220:1::1"],
        false,
    );
    build_client(&k).expect("stream client");
    let ping = ClientKey::new(Profile::Ping, "localhost", &[ip("127.0.0.1")], true);
    build_client(&ping).expect("ping client");
}
