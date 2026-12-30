//! Cached `reqwest` clients for the AI proxy.
//!
//! Every request used to build a fresh client: a new connection pool, a new TLS
//! handshake, no HTTP/2 reuse. Clients are now shared per
//! `(profile, host, pinned IPs, allow_private)`. The pinned addresses are part
//! of the key, so a host that re-resolves to different addresses gets a new
//! client pinned to the new set and DNS-rebinding protection is exactly as
//! strong as with a per-request client: no request can reach an address that
//! was not classified for that very request.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{ip_kind, is_blocked_host_name, IpKind};

/// Idle clients are dropped after this long without use.
pub const IDLE_TTL: Duration = Duration::from_secs(90);
/// Distinct hosts kept warm; a handful of providers plus local servers.
pub const MAX_CLIENTS: usize = 8;
const PROVIDER_READ_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    /// Provider calls: long-lived streaming responses, bounded redirects.
    Stream,
    /// Native provider requests carry API credentials and conversation data.
    Provider,
    Bedrock,
    /// Audio upload with redirects disabled.
    Voice,
    /// Local-model reachability probe: short timeout, no redirects.
    Ping,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ClientKey {
    profile: Profile,
    host: String,
    ips: Vec<IpAddr>,
    allow_private: bool,
}

impl ClientKey {
    pub fn new(profile: Profile, host: &str, ips: &[IpAddr], allow_private: bool) -> Self {
        let mut ips = ips.to_vec();
        ips.sort_unstable();
        ips.dedup();
        Self {
            profile,
            host: host.to_ascii_lowercase(),
            ips,
            allow_private,
        }
    }
}

struct Entry<C> {
    key: ClientKey,
    client: C,
    last_used: Instant,
}

/// Generic over the client so the eviction rules are testable without sockets.
pub struct ClientCache<C> {
    entries: Vec<Entry<C>>,
}

impl<C: Clone> Default for ClientCache<C> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<C: Clone> ClientCache<C> {
    pub fn get_or_insert_with(
        &mut self,
        key: ClientKey,
        now: Instant,
        make: impl FnOnce() -> Result<C, String>,
    ) -> Result<C, String> {
        self.entries
            .retain(|entry| now.saturating_duration_since(entry.last_used) < IDLE_TTL);
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.key == key) {
            entry.last_used = now;
            return Ok(entry.client.clone());
        }
        let client = make()?;
        while self.entries.len() >= MAX_CLIENTS {
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.entries.swap_remove(oldest);
        }
        self.entries.push(Entry {
            key,
            client: client.clone(),
            last_used: now,
        });
        Ok(client)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

static CLIENTS: OnceLock<Mutex<ClientCache<reqwest::Client>>> = OnceLock::new();
static CRYPTO: OnceLock<()> = OnceLock::new();

/// reqwest is built without a bundled provider, so the process needs exactly
/// one installed default. The updater installs the same `ring` provider.
fn ensure_crypto_provider() {
    CRYPTO.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[derive(Debug, PartialEq, Eq)]
pub enum RedirectDecision {
    Follow,
    Stop,
    TooMany,
}

/// DNS redirects must retain the pinned hostname, including with private
/// access. Unclassified DNS answers could otherwise reach metadata services.
/// Literal addresses can be classified here without another DNS lookup.
pub fn redirect_decision(
    next: &reqwest::Url,
    last_previous: Option<&reqwest::Url>,
    previous_len: usize,
    allow_private: bool,
) -> RedirectDecision {
    if previous_len > 10 {
        return RedirectDecision::TooMany;
    }
    match next.scheme() {
        "http" | "https" => {}
        _ => return RedirectDecision::Stop,
    }
    if next.username() != "" || next.password().is_some() {
        return RedirectDecision::Stop;
    }
    let Some(host) = next.host_str() else {
        return RedirectDecision::Stop;
    };
    if is_blocked_host_name(host) {
        return RedirectDecision::Stop;
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        let kind = ip_kind(ip);
        if kind == IpKind::BlockedMetadata {
            return RedirectDecision::Stop;
        }
        if !allow_private && matches!(kind, IpKind::Loopback | IpKind::Private) {
            return RedirectDecision::Stop;
        }
    } else if last_previous.is_none_or(|prev| prev.host_str() != Some(host)) {
        return RedirectDecision::Stop;
    }
    RedirectDecision::Follow
}

fn profile_redirect(
    profile: Profile,
    next: &reqwest::Url,
    from: Option<&reqwest::Url>,
    hops: usize,
    allow_private: bool,
) -> RedirectDecision {
    if profile == Profile::Bedrock
        || profile == Profile::Provider && from.is_some_and(|url| url.origin() != next.origin())
    {
        return RedirectDecision::Stop;
    }
    redirect_decision(next, from, hops, allow_private)
}

fn redirect_policy(profile: Profile, allow_private: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        match profile_redirect(
            profile,
            attempt.url(),
            attempt.previous().last(),
            attempt.previous().len(),
            allow_private,
        ) {
            RedirectDecision::Follow => attempt.follow(),
            RedirectDecision::Stop => attempt.stop(),
            RedirectDecision::TooMany => attempt.error("too many redirects"),
        }
    })
}

/// Without addresses the host is one of the built-in providers, reached the way
/// the system says. A proxy could not reach a model on this computer or network,
/// and it must not see what is sent to an address someone entered.
fn reached_directly(key: &ClientKey) -> bool {
    let entered = matches!(
        key.profile,
        Profile::Provider | Profile::Bedrock | Profile::Voice
    ) && !key.ips.is_empty();
    entered || key.ips.iter().any(|ip| ip_kind(*ip) != IpKind::Public)
}

fn build_client(key: &ClientKey) -> Result<reqwest::Client, String> {
    ensure_crypto_provider();
    let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(10));
    if matches!(key.profile, Profile::Provider | Profile::Bedrock) {
        builder = builder.read_timeout(PROVIDER_READ_TIMEOUT);
    }
    if reached_directly(key) {
        builder = builder.no_proxy();
    }
    // Pin the resolver to the addresses that passed classification. Without
    // this, reqwest's own lookup could return a different (private or
    // metadata) address between classify and connect. The port is filled in
    // from the URL.
    if !key.ips.is_empty() {
        let addrs: Vec<SocketAddr> = key.ips.iter().map(|ip| SocketAddr::new(*ip, 0)).collect();
        builder = builder.resolve_to_addrs(&key.host, &addrs);
    }
    builder = match key.profile {
        Profile::Stream | Profile::Provider | Profile::Bedrock => builder
            .redirect(redirect_policy(key.profile, key.allow_private))
            .pool_idle_timeout(IDLE_TTL)
            .pool_max_idle_per_host(2)
            // One stalled consumer must not starve other streams multiplexed
            // on the same HTTP/2 connection: keep the connection window above
            // the sum of a few stream windows.
            .http2_initial_stream_window_size(256 * 1024)
            .http2_initial_connection_window_size(2 * 1024 * 1024),
        Profile::Voice => builder.redirect(reqwest::redirect::Policy::none()),
        Profile::Ping => builder
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none()),
    };
    builder.build().map_err(|e| e.to_string())
}

/// A client pinned to `ips` for `host`, reused while that exact set is current.
pub fn client_for(
    profile: Profile,
    host: &str,
    ips: &[IpAddr],
    allow_private: bool,
) -> Result<reqwest::Client, String> {
    let key = ClientKey::new(profile, host, ips, allow_private);
    let cache = CLIENTS.get_or_init(|| Mutex::new(ClientCache::default()));
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    cache.get_or_insert_with(key.clone(), Instant::now(), || build_client(&key))
}

#[cfg(test)]
#[path = "tests/clients.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/provider.rs"]
mod provider_tests;
