use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::modules::lsp;

const QUICK_TUNNEL_SUFFIX: &str = ".trycloudflare.com";
/// How long cloudflared has to register its first edge connection.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a tunnel that lost every edge connection may take to get one back.
pub const RECONNECT_GRACE: Duration = Duration::from_secs(20);
const ERROR_CHARS: usize = 300;

pub fn find_cloudflared() -> Option<PathBuf> {
    lsp::env::resolve_binary("cloudflared").or_else(|| {
        [
            "/opt/homebrew/bin/cloudflared",
            "/usr/local/bin/cloudflared",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
    })
}

pub fn args(port: u16, http2: bool) -> Vec<String> {
    let mut args: Vec<String> = ["tunnel", "--no-autoupdate"]
        .into_iter()
        .map(String::from)
        .collect();
    if http2 {
        args.extend(["--protocol".into(), "http2".into()]);
    }
    args.extend(["--url".into(), format!("http://127.0.0.1:{port}")]);
    args
}

pub fn command(binary: &Path, port: u16, http2: bool) -> Command {
    let mut command = Command::new(binary);
    command
        .args(args(port, http2))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}

#[derive(Debug, PartialEq, Eq)]
pub enum LogEvent {
    Url(String),
    Registered(u32),
    Unregistered(u32),
    QuicFailure,
    Error(String),
}

/// Maps one cloudflared log line to the events the supervisor acts on.
pub fn classify(line: &str) -> Vec<LogEvent> {
    let mut events = Vec::new();
    if let Some(url) = parse_quick_tunnel_url(line) {
        events.push(LogEvent::Url(url));
    }
    let index = conn_index(line);
    if line.contains("Unregistered tunnel connection")
        || line.contains("Connection terminated")
        || line.contains("Lost connection with the edge")
    {
        events.extend(index.map(LogEvent::Unregistered));
    } else if line.contains("Registered tunnel connection") {
        events.extend(index.map(LogEvent::Registered));
    }
    let error = line.contains(" ERR ");
    if error || line.contains(" WRN ") {
        let lower = line.to_ascii_lowercase();
        if lower.contains("quic")
            && (lower.contains("failed to dial") || lower.contains("udp to port 7844"))
        {
            events.push(LogEvent::QuicFailure);
        }
    }
    if error {
        events.push(LogEvent::Error(
            line.trim().chars().take(ERROR_CHARS).collect(),
        ));
    }
    events
}

fn conn_index(line: &str) -> Option<u32> {
    const KEY: &str = "connIndex=";
    let rest = &line[line.find(KEY)? + KEY.len()..];
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..digits].parse().ok().filter(|index| *index < 32)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    Probe(String),
    Ready,
    Reconnecting,
    SwitchToHttp2,
    Fail(String),
}

/// Decisions for one cloudflared process. The link is published only after an
/// edge connection registers and the address is confirmed to serve the page,
/// because cloudflared prints the URL before it has any connection (Cloudflare
/// error 1033) and before the name is in DNS.
#[derive(Debug, Default)]
pub struct Attempt {
    http2: bool,
    url: Option<String>,
    live: u32,
    probed: bool,
    last_error: Option<String>,
}

impl Attempt {
    pub fn new(http2: bool) -> Self {
        Self {
            http2,
            ..Self::default()
        }
    }

    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    pub fn on_event(&mut self, event: LogEvent) -> Step {
        match event {
            LogEvent::Url(url) => {
                if self.url.is_none() {
                    self.url = Some(url);
                }
                self.probe_step()
            }
            LogEvent::Registered(index) => {
                let was_down = self.live == 0;
                self.live |= 1 << index;
                match (self.probed, was_down) {
                    (false, _) => self.probe_step(),
                    (true, true) => Step::Ready,
                    (true, false) => Step::Wait,
                }
            }
            LogEvent::Unregistered(index) => {
                let had = self.live != 0;
                self.live &= !(1 << index);
                if self.probed && had && self.live == 0 {
                    Step::Reconnecting
                } else {
                    Step::Wait
                }
            }
            LogEvent::QuicFailure if !self.http2 && !self.probed && self.live == 0 => {
                Step::SwitchToHttp2
            }
            LogEvent::QuicFailure => Step::Wait,
            LogEvent::Error(line) => {
                self.last_error = Some(line);
                Step::Wait
            }
        }
    }

    /// The current phase's deadline passed: the connect window before the
    /// first probe, or the reconnect grace after every connection dropped.
    pub fn on_timeout(&self) -> Step {
        if !self.probed {
            if !self.http2 {
                return Step::SwitchToHttp2;
            }
            return Step::Fail(self.failure("Could not connect to Cloudflare"));
        }
        if self.live == 0 {
            return Step::Fail(self.failure("Lost connection to Cloudflare"));
        }
        Step::Wait
    }

    /// `Err` carries why the address did not work.
    pub fn on_probe(&mut self, outcome: Result<(), String>) -> Step {
        if let Err(reason) = outcome {
            return Step::Fail(format!(
                "The tunnel link did not become reachable: {reason}"
            ));
        }
        self.probed = true;
        if self.live == 0 {
            Step::Reconnecting
        } else {
            Step::Ready
        }
    }

    pub fn on_exit(&mut self) -> String {
        self.last_error
            .take()
            .unwrap_or_else(|| "cloudflared exited".into())
    }

    /// Only one probe per process: once the address worked, edge reconnects
    /// keep the same name and need no new check.
    fn probe_step(&self) -> Step {
        match (&self.url, self.live != 0, self.probed) {
            (Some(url), true, false) => Step::Probe(url.clone()),
            _ => Step::Wait,
        }
    }

    fn failure(&self, summary: &str) -> String {
        match &self.last_error {
            Some(line) => format!("{summary}: {line}"),
            None => summary.to_string(),
        }
    }
}

/// Extracts the assigned quick tunnel URL from a cloudflared log line.
pub fn parse_quick_tunnel_url(line: &str) -> Option<String> {
    line.match_indices("https://").find_map(|(start, scheme)| {
        let rest = &line[start + scheme.len()..];
        let host_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.'))
            .unwrap_or(rest.len());
        let host = &rest[..host_len];
        let label = host.strip_suffix(QUICK_TUNNEL_SUFFIX)?;
        let valid = !label.is_empty()
            && label != "api"
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        valid.then(|| format!("https://{host}"))
    })
}

/// The name servers of trycloudflare.com. The tunnel's address is asked of them directly and
/// never through a caching resolver: cloudflared prints the address seconds before it is in DNS,
/// and a lookup in that gap makes the resolver that asked (the router, and so every phone on its
/// network, or a public one) remember "no such host" for minutes, after which that link never
/// opens however often the code is renewed. Authoritative servers cache nothing.
const NAMESERVERS: [&str; 2] = ["kevin.ns.cloudflare.com", "marjory.ns.cloudflare.com"];
/// A file the page server answers without a session, fetched through the tunnel as the proof.
const PROBE_PATH: &str = "/manifest.webmanifest";
/// How long to wait for the address before showing it anyway, unconfirmed.
pub const REACH_TIMEOUT: Duration = Duration::from_secs(60);
const REACH_RETRY: Duration = Duration::from_secs(1);
const DNS_TIMEOUT: Duration = Duration::from_secs(2);
/// Cloudflare's DNS over HTTPS, asked only on a network that lets no DNS out but through its own
/// resolver (the name servers above never answer there).
const DOH_URL: &str = "https://cloudflare-dns.com/dns-query";
/// A resolver remembers "no such name" for the zone's 60 s, so it is first asked once the name
/// has most likely been published, and then only a few more times before `REACH_TIMEOUT`.
const DOH_FIRST: Duration = Duration::from_secs(10);
const DOH_RETRY: Duration = Duration::from_secs(20);
const DOH_REPLY_CAP: usize = 4096;
const TYPE_A: u16 = 1;

/// A DNS query for `host`'s A record that asks for no recursion: one meant for an
/// authoritative server. `None` for a name DNS cannot carry.
pub fn dns_query(id: u16, host: &str) -> Option<Vec<u8>> {
    let mut packet = Vec::with_capacity(host.len() + 18);
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in host.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&TYPE_A.to_be_bytes());
    packet.extend_from_slice(&1u16.to_be_bytes());
    (packet.len() <= 512).then_some(packet)
}

/// The same query asking for recursion, with id 0 as DNS over HTTPS prefers: one for a resolver.
pub fn dns_query_recursive(host: &str) -> Option<Vec<u8>> {
    let mut packet = dns_query(0, host)?;
    packet[2] |= 0x01;
    Some(packet)
}

#[derive(Debug, PartialEq, Eq)]
pub enum DnsAnswer {
    Found(Vec<Ipv4Addr>),
    /// The name does not exist yet, or holds no A record.
    Missing,
    /// Not a reply to this query, or malformed.
    Invalid,
}

/// Reads the reply to `dns_query(id, ..)`: its A records, if the name has any.
pub fn dns_answer(id: u16, packet: &[u8]) -> DnsAnswer {
    let read = |at: usize| -> Option<u16> {
        Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]))
    };
    // A name in place: labels up to a zero byte, or ending in a two-byte compression pointer.
    let skip_name = |mut at: usize| -> Option<usize> {
        loop {
            let len = *packet.get(at)?;
            match len {
                0 => return Some(at + 1),
                l if l & 0xc0 == 0xc0 => return Some(at + 2),
                l if l & 0xc0 == 0 => at += 1 + l as usize,
                _ => return None,
            }
        }
    };
    let parse = || -> Option<DnsAnswer> {
        let flags = read(2)?;
        if read(0)? != id || flags & 0x8000 == 0 {
            return None;
        }
        match flags & 0x000f {
            0 => {}
            3 => return Some(DnsAnswer::Missing),
            _ => return None,
        }
        let (questions, answers) = (read(4)?, read(6)?);
        let mut at = 12;
        for _ in 0..questions {
            at = skip_name(at)? + 4;
        }
        let mut found = Vec::new();
        for _ in 0..answers {
            at = skip_name(at)?;
            let (kind, length) = (read(at)?, read(at + 8)? as usize);
            let data = packet.get(at + 10..at + 10 + length)?;
            if kind == TYPE_A && length == 4 {
                found.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
            }
            at += 10 + length;
        }
        Some(if found.is_empty() {
            DnsAnswer::Missing
        } else {
            DnsAnswer::Found(found)
        })
    };
    parse().unwrap_or(DnsAnswer::Invalid)
}

/// Asks trycloudflare.com's own name servers for `host`, over UDP, a couple of seconds each.
fn authoritative_lookup(host: &str) -> Result<DnsAnswer, String> {
    let mut id = [0u8; 2];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut id)
        .map_err(|_| "no randomness for a DNS query".to_string())?;
    let id = u16::from_be_bytes(id);
    let query = dns_query(id, host).ok_or("not a DNS name")?;
    let mut reason = "no name server answered".to_string();
    let servers = NAMESERVERS
        .iter()
        .filter_map(|name| (*name, 53).to_socket_addrs().ok())
        .flatten();
    for server in servers {
        let bind: SocketAddr = if server.is_ipv4() {
            (Ipv4Addr::UNSPECIFIED, 0).into()
        } else {
            (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
        };
        let asked = UdpSocket::bind(bind).and_then(|socket| {
            socket.set_read_timeout(Some(DNS_TIMEOUT))?;
            socket.connect(server)?;
            socket.send(&query)?;
            let mut reply = [0u8; 1500];
            let len = socket.recv(&mut reply)?;
            Ok(dns_answer(id, &reply[..len]))
        });
        match asked {
            Ok(DnsAnswer::Invalid) => {
                reason = "a name server sent a reply that does not fit".into()
            }
            Ok(answer) => return Ok(answer),
            Err(error) => reason = format!("name server {server}: {error}"),
        }
    }
    Err(reason)
}

/// Asks Cloudflare's resolver over HTTPS, for a network where `authoritative_lookup` cannot.
async fn doh_lookup(host: &str) -> Result<DnsAnswer, String> {
    let query = dns_query_recursive(host).ok_or("not a DNS name")?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let failed = |error: reqwest::Error| format!("DNS over HTTPS: {}", error.without_url());
    let reply = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(failed)?
        .post(DOH_URL)
        .header(reqwest::header::CONTENT_TYPE, "application/dns-message")
        .header(reqwest::header::ACCEPT, "application/dns-message")
        .body(query)
        .send()
        .await
        .map_err(failed)?;
    if !reply.status().is_success() {
        return Err(format!(
            "DNS over HTTPS answered HTTP {}",
            reply.status().as_u16()
        ));
    }
    if reply
        .content_length()
        .is_some_and(|len| len > DOH_REPLY_CAP as u64)
    {
        return Err("DNS over HTTPS sent a reply that is too long".into());
    }
    let body = reply.bytes().await.map_err(failed)?;
    if body.len() > DOH_REPLY_CAP {
        return Err("DNS over HTTPS sent a reply that is too long".into());
    }
    Ok(dns_answer(0, &body))
}

fn pinned_client(host: &str, ip: Ipv4Addr) -> Result<reqwest::Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(6))
        .resolve(host, SocketAddr::from((ip, 443)))
        .build()
        .map_err(|error| error.without_url().to_string())
}

async fn serves_page(url: &str, host: &str, ip: Ipv4Addr) -> Result<(), String> {
    let reply = pinned_client(host, ip)?
        .get(format!("{url}{PROBE_PATH}"))
        .send()
        .await
        .map_err(|error| format!("tunnel: {}", error.without_url()))?;
    match reply.status().as_u16() {
        200 => Ok(()),
        code => Err(format!("tunnel answered HTTP {code}")),
    }
}

/// Fetches the page's manifest through an address resolved the ordinary way:
/// the check for a relay, whose fixed name is in DNS long before Terax starts.
pub async fn serves_page_unpinned(url: &str) -> Result<(), String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let reply = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|error| error.without_url().to_string())?
        .get(format!("{url}{PROBE_PATH}"))
        .send()
        .await
        .map_err(|error| format!("relay: {}", error.without_url()))?;
    match reply.status().as_u16() {
        200 => Ok(()),
        code => Err(format!("relay answered HTTP {code}")),
    }
}

/// What the reachability check learned about a tunnel address.
#[derive(Debug, PartialEq, Eq)]
pub enum Reachability {
    /// The name is in public DNS and the tunnel served the page.
    Reachable,
    /// DNS answered, but the name never appeared or the tunnel never served
    /// the page: this tunnel is broken and a new one should be started.
    Unreachable(String),
    /// No lookup could be made at all (a network that blocks both direct DNS
    /// and DNS over HTTPS), so a new tunnel would fare no better.
    Unconfirmed(String),
    /// `current` said this start was replaced or stopped.
    Cancelled,
}

/// Which outcome a check that ran out of time reports: whether any lookup
/// ever got a real answer decides between broken and merely unchecked.
pub fn timed_out(answered: bool, reason: String) -> Reachability {
    if answered {
        Reachability::Unreachable(reason)
    } else {
        Reachability::Unconfirmed(reason)
    }
}

/// Waits until a quick tunnel's address is in public DNS and serves the page through the tunnel,
/// so the link is never handed out before it works. Gives up after `REACH_TIMEOUT`, or at once
/// when `current` says this start was replaced, with the last reason it was not reachable.
pub async fn wait_reachable(url: &str, current: impl Fn() -> bool) -> Reachability {
    let Some(host) = url.strip_prefix("https://").map(str::to_string) else {
        return Reachability::Unreachable("not an https address".into());
    };
    let started = Instant::now();
    let mut reason = "the address did not appear in DNS".to_string();
    let mut answered = false;
    // Set once the name servers cannot be reached: the rest of this start asks over HTTPS.
    let mut next_doh: Option<Instant> = None;
    while started.elapsed() < REACH_TIMEOUT {
        if !current() {
            return Reachability::Cancelled;
        }
        let lookup = match next_doh {
            Some(due) if Instant::now() < due => {
                tokio::time::sleep(
                    due.saturating_duration_since(Instant::now())
                        .min(REACH_RETRY),
                )
                .await;
                continue;
            }
            Some(_) => {
                next_doh = Some(Instant::now() + DOH_RETRY);
                doh_lookup(&host).await
            }
            None => {
                let asked = host.clone();
                let lookup = tokio::task::spawn_blocking(move || authoritative_lookup(&asked))
                    .await
                    .unwrap_or_else(|_| Err("the DNS lookup stopped".into()));
                if lookup.is_err() {
                    next_doh = Some(started + DOH_FIRST);
                }
                lookup
            }
        };
        match lookup {
            Ok(DnsAnswer::Found(addresses)) => {
                answered = true;
                match serves_page(url, &host, addresses[0]).await {
                    Ok(()) => return Reachability::Reachable,
                    Err(error) => reason = error,
                }
            }
            Ok(DnsAnswer::Missing) => {
                answered = true;
                reason = "the address did not appear in DNS".into();
            }
            Ok(DnsAnswer::Invalid) => reason = "a DNS reply did not fit the question".into(),
            Err(error) => reason = error,
        }
        tokio::time::sleep(REACH_RETRY).await;
    }
    timed_out(answered, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolver_queries_ask_for_recursion_with_id_zero() {
        let query = dns_query_recursive("ab-c.trycloudflare.com").unwrap();
        assert_eq!(&query[..12], &[0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            &query[12..],
            &dns_query(7, "ab-c.trycloudflare.com").unwrap()[12..]
        );
        assert_eq!(dns_query_recursive("a..com"), None);
    }

    #[test]
    fn dns_queries_ask_for_an_a_record_without_recursion() {
        let query = dns_query(0xbeef, "ab-c.trycloudflare.com").unwrap();
        assert_eq!(&query[..12], &[0xbe, 0xef, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            &query[12..],
            b"\x04ab-c\x0dtrycloudflare\x03com\x00\x00\x01\x00\x01"
        );
        assert_eq!(dns_query(1, "a..com"), None);
        assert_eq!(dns_query(1, &format!("{}.com", "x".repeat(64))), None);
    }

    fn reply(id: u16, rcode: u8, answers: &[[u8; 4]]) -> Vec<u8> {
        let mut packet = dns_query(id, "a.trycloudflare.com").unwrap();
        packet[2] = 0x84;
        packet[3] = rcode;
        packet[7] = answers.len() as u8;
        // A CNAME first, as a resolver could send, then the addresses; names compressed.
        packet[7] += 1;
        packet.extend_from_slice(&[0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xc0, 12]);
        for ip in answers {
            packet.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 1, 44, 0, 4]);
            packet.extend_from_slice(ip);
        }
        packet
    }

    #[test]
    fn dns_answers_give_the_addresses_of_a_name_that_exists() {
        assert_eq!(
            dns_answer(7, &reply(7, 0, &[[104, 16, 230, 132], [104, 16, 231, 132]])),
            DnsAnswer::Found(vec![
                Ipv4Addr::new(104, 16, 230, 132),
                Ipv4Addr::new(104, 16, 231, 132)
            ])
        );
        assert_eq!(dns_answer(7, &reply(7, 0, &[])), DnsAnswer::Missing);
        assert_eq!(dns_answer(7, &reply(7, 3, &[])), DnsAnswer::Missing);
        assert_eq!(
            dns_answer(8, &reply(7, 0, &[[1, 2, 3, 4]])),
            DnsAnswer::Invalid
        );
        assert_eq!(dns_answer(7, &reply(7, 2, &[])), DnsAnswer::Invalid);
        let mut cut = reply(7, 0, &[[1, 2, 3, 4]]);
        cut.truncate(cut.len() - 2);
        assert_eq!(dns_answer(7, &cut), DnsAnswer::Invalid);
        assert_eq!(
            dns_answer(7, &dns_query(7, "a.trycloudflare.com").unwrap()),
            DnsAnswer::Invalid
        );
    }

    #[test]
    fn extracts_quick_tunnel_url_from_banner() {
        let line = "2026-11-02T10:00:00Z INF |  https://brave-cat-sun-moon.trycloudflare.com                    |";
        assert_eq!(
            parse_quick_tunnel_url(line).as_deref(),
            Some("https://brave-cat-sun-moon.trycloudflare.com")
        );
    }

    #[test]
    fn ignores_other_hosts_and_api_endpoint() {
        assert_eq!(
            parse_quick_tunnel_url("see https://developers.cloudflare.com/x"),
            None
        );
        assert_eq!(
            parse_quick_tunnel_url("https://api.trycloudflare.com/tunnel"),
            None
        );
        assert_eq!(
            parse_quick_tunnel_url("https://evil.trycloudflare.com.attacker.io"),
            None
        );
        assert_eq!(
            parse_quick_tunnel_url("https://a.b.trycloudflare.com"),
            None
        );
        assert_eq!(parse_quick_tunnel_url("no url here"), None);
        assert_eq!(
            parse_quick_tunnel_url(
                "INF Thank you for trying Cloudflare Tunnel (https://www.cloudflare.com/website-terms/) \
                 then https://developers.cloudflare.com/cloudflare-one/connections/connect-apps"
            ),
            None
        );
        assert_eq!(
            parse_quick_tunnel_url(
                "terms https://www.cloudflare.com/x then https://ok-1.trycloudflare.com |"
            )
            .as_deref(),
            Some("https://ok-1.trycloudflare.com")
        );
    }

    const URL: &str = "https://brave-cat-sun-moon.trycloudflare.com";

    #[test]
    fn passes_http2_only_when_asked() {
        assert_eq!(
            args(4100, false),
            [
                "tunnel",
                "--no-autoupdate",
                "--url",
                "http://127.0.0.1:4100"
            ]
        );
        assert_eq!(
            args(4100, true),
            [
                "tunnel",
                "--no-autoupdate",
                "--protocol",
                "http2",
                "--url",
                "http://127.0.0.1:4100"
            ]
        );
    }

    #[test]
    fn classifies_connection_lifecycle_lines() {
        assert_eq!(
            classify(
                "2026-12-03T10:00:01Z INF Registered tunnel connection connIndex=2 \
                 connection=6f1c event=0 ip=198.41.200.13 location=ams07 protocol=quic"
            ),
            [LogEvent::Registered(2)]
        );
        assert_eq!(
            classify(
                "2026-12-03T10:00:01Z INF Unregistered tunnel connection connIndex=1 event=0 ip=1.2.3.4"
            ),
            [LogEvent::Unregistered(1)]
        );
        let terminated = "2026-12-03T10:00:01Z ERR Connection terminated error=\"x\" connIndex=0";
        assert_eq!(
            classify(terminated),
            [
                LogEvent::Unregistered(0),
                LogEvent::Error(terminated.into())
            ]
        );
        assert_eq!(
            classify("2026-12-03T10:00:01Z INF Registered tunnel connection connIndex=99"),
            []
        );
        assert_eq!(
            classify("2026-12-03T10:00:00Z INF Initial protocol quic"),
            []
        );
        assert_eq!(
            classify("2026-11-02T10:00:00Z INF |  https://brave-cat-sun-moon.trycloudflare.com  |"),
            [LogEvent::Url(URL.into())]
        );
    }

    #[test]
    fn detects_quic_dial_failures() {
        let dial = "2026-12-03T10:00:05Z ERR Failed to dial a quic connection \
                    error=\"failed to dial to edge with quic: timeout: no recent network activity\" \
                    connIndex=0 event=0 ip=198.41.192.227";
        let events = classify(dial);
        assert_eq!(events[0], LogEvent::QuicFailure);
        assert!(matches!(events[1], LogEvent::Error(_)));
        let udp = "2026-12-03T10:00:05Z WRN If this log occurs persistently, and cloudflared is \
                   unable to connect to Cloudflare Network with `quic` protocol, then most likely \
                   your machine/network is getting its egress UDP to port 7844 (or others) blocked";
        assert_eq!(classify(udp), [LogEvent::QuicFailure]);
    }

    #[test]
    fn link_is_ready_only_after_registration_and_a_working_address() {
        let mut attempt = Attempt::new(false);
        assert_eq!(attempt.on_event(LogEvent::Url(URL.into())), Step::Wait);
        assert_eq!(
            attempt.on_event(LogEvent::Registered(0)),
            Step::Probe(URL.into())
        );
        assert_eq!(attempt.on_probe(Ok(())), Step::Ready);
        assert_eq!(attempt.on_event(LogEvent::Registered(1)), Step::Wait);
        assert_eq!(
            attempt.on_event(LogEvent::Url(URL.into())),
            Step::Wait,
            "a probed address is not checked again"
        );
        assert_eq!(attempt.url(), Some(URL));

        let mut attempt = Attempt::new(false);
        assert_eq!(attempt.on_event(LogEvent::Registered(0)), Step::Wait);
        assert_eq!(
            attempt.on_event(LogEvent::Url(URL.into())),
            Step::Probe(URL.into())
        );
        assert_eq!(
            attempt.on_probe(Err("tunnel answered HTTP 530".into())),
            Step::Fail("The tunnel link did not become reachable: tunnel answered HTTP 530".into())
        );
    }

    #[test]
    fn quic_trouble_switches_to_http2_once() {
        let mut attempt = Attempt::new(false);
        attempt.on_event(LogEvent::Url(URL.into()));
        assert_eq!(attempt.on_event(LogEvent::QuicFailure), Step::SwitchToHttp2);
        assert_eq!(Attempt::new(false).on_timeout(), Step::SwitchToHttp2);

        let mut attempt = Attempt::new(true);
        assert_eq!(attempt.on_event(LogEvent::QuicFailure), Step::Wait);
        attempt.on_event(LogEvent::Error("ERR boom".into()));
        assert_eq!(
            attempt.on_timeout(),
            Step::Fail("Could not connect to Cloudflare: ERR boom".into())
        );
        assert_eq!(attempt.on_exit(), "ERR boom");

        let mut attempt = Attempt::new(false);
        attempt.on_event(LogEvent::Registered(0));
        assert_eq!(attempt.on_event(LogEvent::QuicFailure), Step::Wait);
    }

    #[test]
    fn losing_every_connection_reconnects_then_fails() {
        let mut attempt = Attempt::new(false);
        attempt.on_event(LogEvent::Url(URL.into()));
        attempt.on_event(LogEvent::Registered(0));
        attempt.on_event(LogEvent::Registered(3));
        attempt.on_probe(Ok(()));
        assert_eq!(attempt.on_event(LogEvent::Unregistered(0)), Step::Wait);
        assert_eq!(attempt.on_timeout(), Step::Wait);
        assert_eq!(
            attempt.on_event(LogEvent::Unregistered(3)),
            Step::Reconnecting
        );
        assert_eq!(attempt.on_event(LogEvent::Unregistered(3)), Step::Wait);
        assert_eq!(attempt.on_event(LogEvent::Registered(2)), Step::Ready);
        attempt.on_event(LogEvent::Unregistered(2));
        assert_eq!(
            attempt.on_timeout(),
            Step::Fail("Lost connection to Cloudflare".into())
        );
        assert_eq!(attempt.on_exit(), "cloudflared exited");
    }

    #[test]
    fn a_check_that_never_got_an_answer_is_unconfirmed_not_broken() {
        assert_eq!(
            timed_out(true, "tunnel answered HTTP 530".into()),
            Reachability::Unreachable("tunnel answered HTTP 530".into())
        );
        assert_eq!(
            timed_out(false, "no name server answered".into()),
            Reachability::Unconfirmed("no name server answered".into())
        );
    }

    #[tokio::test]
    async fn a_replaced_start_stops_checking_at_once() {
        assert_eq!(wait_reachable(URL, || false).await, Reachability::Cancelled);
        assert!(matches!(
            wait_reachable("http://x.trycloudflare.com", || true).await,
            Reachability::Unreachable(_)
        ));
    }
}
