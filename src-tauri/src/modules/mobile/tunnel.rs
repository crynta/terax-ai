use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::modules::lsp;

const QUICK_TUNNEL_SUFFIX: &str = ".trycloudflare.com";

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

pub fn spawn(
    binary: &PathBuf,
    port: u16,
    mut on_line: impl FnMut(&str) + Send + 'static,
    on_exit: impl FnOnce() + Send + 'static,
) -> std::io::Result<Child> {
    let mut child = Command::new(binary)
        .args([
            "tunnel",
            "--no-autoupdate",
            "--url",
            &format!("http://127.0.0.1:{port}"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = child.stderr.take().expect("piped stderr");
    std::thread::Builder::new()
        .name("terax-mobile-tunnel".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(line) => on_line(&line),
                    Err(_) => break,
                }
            }
            on_exit();
        })?;
    Ok(child)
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

/// Waits until a quick tunnel's address is in public DNS and serves the page through the tunnel,
/// so the link is never handed out before it works. Gives up after `REACH_TIMEOUT`, or at once
/// when `current` says this start was replaced, with the last reason it was not reachable.
pub async fn wait_reachable(url: &str, current: impl Fn() -> bool) -> Result<(), String> {
    let host = url
        .strip_prefix("https://")
        .ok_or("not an https address")?
        .to_string();
    let started = Instant::now();
    let mut reason = "the address did not appear in DNS".to_string();
    // Set once the name servers cannot be reached: the rest of this start asks over HTTPS.
    let mut next_doh: Option<Instant> = None;
    while started.elapsed() < REACH_TIMEOUT {
        if !current() {
            return Err("phone access was restarted".into());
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
            Ok(DnsAnswer::Found(addresses)) => match serves_page(url, &host, addresses[0]).await {
                Ok(()) => return Ok(()),
                Err(error) => reason = error,
            },
            Ok(_) => reason = "the address did not appear in DNS".into(),
            Err(error) => reason = error,
        }
        tokio::time::sleep(REACH_RETRY).await;
    }
    Err(reason)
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
}
