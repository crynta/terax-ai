use std::borrow::Cow;
use std::collections::HashMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{future::Abortable, FutureExt, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use tauri::ipc::{InvokeBody, JavaScriptChannelId, Request, Response};
use tauri::{AppHandle, State, WebviewWindow};
use terax_ai::runtime::RequestError;

mod clients;
mod ip;
mod stream;
use super::ipc_body;
use clients::{client_for, Profile};
use ip::{ip_kind, IpKind};
pub use stream::AiStreamState;

const HEADER_BLOCKLIST: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "transfer-encoding",
    "upgrade",
    "trailer",
    "expect",
];

fn is_blocked_host_name(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    matches!(
        host.as_str(),
        "metadata.google.internal" | "metadata" | "metadata.azure.com"
    )
}

fn permanent(message: String) -> RequestError {
    RequestError {
        message,
        retryable: false,
        previous_response_missing: false,
    }
}

fn dns_failure(error: std::io::Error) -> RequestError {
    use std::io::ErrorKind;
    // Some system resolvers report transient and permanent lookup failures
    // with the same opaque I/O kind. Bound retries in the runtime in that case.
    RequestError {
        retryable: !matches!(
            error.kind(),
            ErrorKind::NotFound | ErrorKind::InvalidInput | ErrorKind::PermissionDenied
        ),
        ..permanent(format!("dns: {error}"))
    }
}

/// Resolve `host` once and return both its safety classification and the
/// concrete IPs we resolved. Callers can pin reqwest to these IPs to defeat
/// DNS rebinding (where a second lookup returns a different address).
async fn resolve_and_classify(host: &str) -> Result<(IpKind, Vec<IpAddr>), RequestError> {
    // Direct literal? Skip DNS. `Url::host_str` keeps the brackets of IPv6.
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return Ok((ip_kind(ip), vec![ip]));
    }
    let host_owned = host.to_string();
    let lookup = tokio::task::spawn_blocking(move || {
        (host_owned.as_str(), 0u16)
            .to_socket_addrs()
            .map(|it| it.map(|a| a.ip()).collect::<Vec<_>>())
    })
    .await
    .map_err(|e| permanent(e.to_string()))?
    .map_err(dns_failure)?;
    if lookup.is_empty() {
        return Err(permanent("dns: no addresses".into()));
    }
    let mut worst = IpKind::Public;
    for ip in &lookup {
        let k = ip_kind(*ip);
        worst = match (worst, k) {
            (_, IpKind::BlockedMetadata) => IpKind::BlockedMetadata,
            (IpKind::BlockedMetadata, _) => IpKind::BlockedMetadata,
            (IpKind::Public, x) => x,
            (x, IpKind::Public) => x,
            (a, _) => a,
        };
    }
    Ok((worst, lookup))
}

fn validate_url(url: &str, allow_private: bool) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid url: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        s => return Err(format!("scheme not allowed: {s}")),
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err("userinfo in url is not allowed".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "missing host".to_string())?;
    if is_blocked_host_name(host) {
        return Err(format!("host not allowed: {host}"));
    }
    // The actual IP classification has to be async — caller does it.
    let _ = allow_private;
    Ok(parsed)
}

/// Classify the host AND return safe IPs to pin reqwest's resolver to.
/// Defeats DNS rebinding (second-lookup-returns-different-IP) by reusing
/// exactly the addresses that passed `ip_kind`.
async fn classify_and_collect_safe_ips(
    host: &str,
    allow_private: bool,
) -> Result<Vec<IpAddr>, RequestError> {
    let (worst, ips) = resolve_and_classify(host).await?;
    match worst {
        IpKind::BlockedMetadata => return Err(permanent(format!("host not allowed: {host}"))),
        IpKind::Loopback | IpKind::Private if !allow_private => {
            return Err(permanent(format!(
                "host {host} resolves to a private/loopback address; this endpoint requires explicit opt-in",
            )));
        }
        _ => {}
    }
    let safe: Vec<IpAddr> = ips
        .into_iter()
        .filter(|ip| match ip_kind(*ip) {
            IpKind::BlockedMetadata => false,
            IpKind::Loopback | IpKind::Private => allow_private,
            IpKind::Public => true,
        })
        .collect();
    if safe.is_empty() {
        return Err(permanent(format!("host {host}: no safe IPs")));
    }
    Ok(safe)
}

fn sanitize_headers(headers: Option<HashMap<String, String>>) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::new();
    let Some(h) = headers else { return Ok(map) };
    for (k, v) in h {
        let lower = k.to_ascii_lowercase();
        if HEADER_BLOCKLIST.contains(&lower.as_str()) {
            return Err(format!("header not allowed: {k}"));
        }
        // CRLF injection: header value must not contain CR / LF / NUL.
        if v.as_bytes().iter().any(|b| matches!(b, 0 | b'\r' | b'\n')) {
            return Err(format!("header value contains control bytes: {k}"));
        }
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| e.to_string())?;
        let value = HeaderValue::from_str(&v).map_err(|e| e.to_string())?;
        map.insert(name, value);
    }
    Ok(map)
}

async fn ping_models(base_url: &str, api_key: Option<&str>) -> Result<u16, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("empty base url".into());
    }
    let probe = format!("{trimmed}/models");
    let parsed = validate_url(&probe, true)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "missing host".to_string())?
        .to_string();
    let safe_ips = classify_and_collect_safe_ips(&host, true)
        .await
        .map_err(|e| e.message)?;

    let client = client_for(Profile::Ping, &host, &safe_ips, true)?;
    let mut request = client.get(parsed);
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        request = request.bearer_auth(key);
    }
    request
        .send()
        .await
        .map(|r| r.status().as_u16())
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn lm_ping(
    app: AppHandle,
    base_url: String,
    api_key_account: Option<String>,
) -> Result<u16, String> {
    let api_key = match api_key_account
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(account) => crate::modules::secrets::secrets_get(
            app,
            terax_ai::wire::KEYRING_SERVICE.into(),
            account.into(),
        )
        .await?,
        None => None,
    };
    ping_models(&base_url, api_key.as_deref()).await
}

// AI HTTP proxy — bypasses webview CORS / Mixed-Content / PNA so local-network
// model servers (LM Studio, Ollama, vLLM) work in the production bundle.

async fn guarded_request(
    profile: Profile,
    url: &str,
    method: &str,
    allow_private: bool,
    headers: Option<HashMap<String, String>>,
    body: Option<Bytes>,
) -> Result<reqwest::RequestBuilder, RequestError> {
    let parsed = validate_url(url, allow_private).map_err(permanent)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| permanent("missing host".into()))?;
    let method = Method::from_bytes(method.as_bytes()).map_err(|e| permanent(e.to_string()))?;
    let headers = sanitize_headers(headers).map_err(permanent)?;
    // The address of a built-in provider is fixed and HTTPS proves who answers.
    // A proxy or VPN tool may resolve its name, often to a reserved address.
    // Only an address someone entered may be private, so that flag tells them apart.
    let built_in =
        !allow_private && parsed.scheme() == "https" && terax_ai::wire::is_built_in_host(host);
    let ips = if built_in {
        Vec::new()
    } else {
        classify_and_collect_safe_ips(host, allow_private).await?
    };
    let client = client_for(profile, host, &ips, allow_private).map_err(permanent)?;
    let mut request = client.request(method, parsed).headers(headers);
    if let Some(body) = body {
        request = request.body(body);
    }
    Ok(request)
}

/// Audio uses the guarded public provider resolver or addresses proven to be
/// loopback. The voice client never follows redirects.
pub(crate) async fn voice_request(
    url: &str,
    local: bool,
    headers: HashMap<String, String>,
    body: Bytes,
    timeout: Duration,
) -> Result<String, String> {
    const MAX_RESPONSE_BYTES: usize = 64 * 1024;
    let request = async {
        let request = if local {
            let parsed = validate_url(url, true)?;
            let host = parsed.host_str().ok_or("missing host")?;
            let ips = voice_loopback_addresses(host)?;
            client_for(Profile::Voice, host, &ips, true)?
                .post(parsed)
                .headers(sanitize_headers(Some(headers))?)
                .body(body)
        } else {
            guarded_request(
                Profile::Voice,
                url,
                "POST",
                false,
                Some(headers),
                Some(body),
            )
            .await
            .map_err(|error| error.message)?
        };
        let mut response = request
            .send()
            .await
            .map_err(|err| err.without_url().to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Transcription failed (HTTP {status})"));
        }
        let mut text = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|err| err.without_url().to_string())?
        {
            if chunk.len() > MAX_RESPONSE_BYTES - text.len() {
                return Err("Transcription exceeds the response size limit".into());
            }
            text.extend_from_slice(&chunk);
        }
        String::from_utf8(text).map_err(|_| "Transcription was not valid text".into())
    };
    tokio::time::timeout(timeout, request)
        .await
        .map_err(|_| "Transcription timed out")?
}

pub(crate) fn voice_loopback_addresses(host: &str) -> Result<Vec<IpAddr>, String> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]);
    }
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok();
    match ip {
        Some(ip) if ip.is_loopback() => Ok(vec![ip]),
        _ => Err("Whisper.cpp requires a loopback address".into()),
    }
}

fn previous_response_not_found(body: &serde_json::Value) -> bool {
    body["error"]["code"] == "previous_response_not_found"
}

/// What the provider says went wrong, without anything from `secrets`.
fn provider_message(body: &serde_json::Value, secrets: &[String]) -> Option<String> {
    const MAX_CHARS: usize = 300;
    // Gemini and some compatible servers wrap the error in a list.
    let body = body.get(0).unwrap_or(body);
    let message = [
        &body["error"]["message"],
        &body["error"],
        &body["message"],
        &body["detail"],
    ]
    .into_iter()
    .find_map(|value| value.as_str())?;
    let mut line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    line.retain(|c| !c.is_control());
    // Last, because a control character could have split the key.
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        line = line.replace(secret.as_str(), "[key]");
    }
    if let Some((end, _)) = line.char_indices().nth(MAX_CHARS) {
        line.truncate(end);
        line.push('…');
    }
    (!line.is_empty()).then_some(line)
}

async fn error_body(mut response: reqwest::Response) -> serde_json::Value {
    const MAX_ERROR_BYTES: usize = 8 * 1024;
    let read = async {
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= MAX_ERROR_BYTES - body.len() => {
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => return serde_json::from_slice(&body).unwrap_or_default(),
                _ => return serde_json::Value::Null,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .unwrap_or_default()
}

/// OpenCode's own models refuse a request that names no session. Any value will
/// do, so it is random and lasts until Terax is closed.
fn opencode_session(url: &str) -> Option<(&'static str, &'static str)> {
    static SESSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let url = reqwest::Url::parse(url).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("opencode.ai") {
        return None;
    }
    SESSION
        .get_or_init(|| super::control::generate_token().ok())
        .as_deref()
        .map(|id| ("x-opencode-session", id))
}

pub(crate) struct ProviderTransport;

impl terax_ai::runtime::Transport for ProviderTransport {
    fn send(
        &self,
        request: terax_ai::wire::HttpRequest,
    ) -> futures_util::future::BoxFuture<
        '_,
        Result<terax_ai::runtime::Body, terax_ai::runtime::RequestError>,
    > {
        use terax_ai::runtime::Body;
        Box::pin(async move {
            let has_previous_response = request.body["previous_response_id"].is_string();
            let body = serde_json::to_vec(&request.body).map_err(|e| permanent(e.to_string()))?;
            if body.len() > MAX_REQUEST_BYTES {
                return Err(permanent("provider request exceeds size limit".into()));
            }
            let secrets: Vec<String> = ["authorization", "x-api-key", "x-goog-api-key"]
                .iter()
                .filter_map(|name| request.headers.get(*name))
                .map(|value| value.trim_start_matches("Bearer ").to_owned())
                .collect();
            let mut headers: HashMap<String, String> = request.headers.into_iter().collect();
            if let Some((name, value)) = opencode_session(&request.url) {
                headers.insert(name.into(), value.into());
            }
            let req = guarded_request(
                Profile::Provider,
                &request.url,
                "POST",
                request.allow_private,
                Some(headers),
                Some(body.into()),
            )
            .await?;
            let response = req.send().await.map_err(|e| RequestError {
                retryable: e.is_connect() || e.is_timeout(),
                ..permanent(e.without_url().to_string())
            })?;
            let status = response.status();
            if !status.is_success() {
                let body = error_body(response).await;
                let message = match provider_message(&body, &secrets) {
                    Some(reason) => format!("{reason} (HTTP {})", status.as_u16()),
                    None => format!("provider returned HTTP {status}"),
                };
                return Err(RequestError {
                    retryable: status.is_server_error() || matches!(status.as_u16(), 408 | 429),
                    previous_response_missing: has_previous_response
                        && matches!(status.as_u16(), 400 | 404)
                        && previous_response_not_found(&body),
                    ..permanent(message)
                });
            }
            Ok(Box::pin(
                response
                    .bytes_stream()
                    .map(|r| r.map_err(|e| e.without_url().to_string())),
            ) as Body)
        })
    }
}

fn header_map_to_strings(headers: &HeaderMap) -> HashMap<String, String> {
    let mut out = HashMap::with_capacity(headers.len());
    for (k, v) in headers {
        if let Ok(s) = v.to_str() {
            out.insert(k.as_str().to_ascii_lowercase(), s.to_string());
        }
    }
    out
}

#[derive(Serialize)]
struct StreamHeaders {
    status: u16,
    headers: HashMap<String, String>,
}

/// Packet kinds the webview decodes: 0 headers, 1 body, 2 end, 3 error.
fn stream_packet(kind: u8, bytes: &[u8]) -> Response {
    let mut packet = Vec::with_capacity(bytes.len() + 1);
    packet.push(kind);
    packet.extend_from_slice(bytes);
    Response::new(packet)
}

const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;

/// The IPC message owns the request buffer and frees it when the command
/// returns, while the request task outlives the command, so exactly one copy
/// is needed to hand the body over. The platform fallback that delivers JSON
/// instead of raw bytes is handled by `ipc_body`.
fn request_body(body: &InvokeBody) -> Result<Option<Bytes>, String> {
    let bytes = ipc_body::bytes_of(body, MAX_REQUEST_BYTES, ipc_body::JSON_FALLBACK_MAX_BYTES)?;
    Ok(match bytes {
        _ if bytes.is_empty() => None,
        Cow::Borrowed(raw) => Some(Bytes::copy_from_slice(raw)),
        Cow::Owned(vec) => Some(Bytes::from(vec)),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamRequest {
    request_id: String,
    url: String,
    method: String,
    headers: Option<HashMap<String, String>>,
    allow_private_network: Option<bool>,
    on_event: JavaScriptChannelId,
}

#[tauri::command]
pub async fn ai_http_stream(
    window: WebviewWindow,
    state: State<'_, AiStreamState>,
    request: Request<'_>,
) -> Result<(), String> {
    let metadata = request
        .headers()
        .get("x-terax-ai-request")
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= 64 * 1024)
        .ok_or("missing or oversized AI request metadata")?;
    let StreamRequest {
        request_id,
        url,
        method,
        headers,
        allow_private_network,
        on_event,
    } = serde_json::from_str(metadata).map_err(|e| e.to_string())?;
    let on_event = on_event.channel_on::<_, Response>(window.as_ref().clone());
    let body = request_body(request.body())?;
    let (lease, registration) = state.start(window.label(), &request_id)?;
    tauri::async_runtime::spawn(async move {
        let run = async {
            let allow_private = allow_private_network.unwrap_or(false);
            let request =
                guarded_request(Profile::Stream, &url, &method, allow_private, headers, body)
                    .await
                    .map_err(|e| e.message)?;
            let response = request.send().await.map_err(|e| e.to_string())?;
            let metadata = serde_json::to_vec(&StreamHeaders {
                status: response.status().as_u16(),
                headers: header_map_to_strings(response.headers()),
            })
            .map_err(|e| e.to_string())?;
            on_event
                .send(stream_packet(0, &metadata))
                .map_err(|e| e.to_string())?;
            pump(response.bytes_stream(), &lease.control, |packet| {
                on_event
                    .send(Response::new(packet))
                    .map_err(|e| e.to_string())
            })
            .await?;
            on_event
                .send(stream_packet(2, &[]))
                .map_err(|e| e.to_string())?;
            Ok::<(), String>(())
        };
        if let Ok(Err(error)) = Abortable::new(run, registration).await {
            let _ = on_event.send(stream_packet(3, error.as_bytes()));
        }
        drop(lease);
    });
    Ok(())
}

/// Moves a response body to the webview under byte-window flow control.
/// Network chunks that are already available are coalesced into one packet, and
/// while the window is full the next packet keeps filling from the network, so
/// a slow consumer sees fewer, larger messages rather than a backlog of tiny
/// ones.
async fn pump<S, E>(
    mut chunks: S,
    control: &stream::StreamControl,
    mut send: impl FnMut(Vec<u8>) -> Result<(), String>,
) -> Result<(), String>
where
    S: futures_util::Stream<Item = Result<Bytes, E>> + Unpin,
    E: std::fmt::Display,
{
    use stream::{fill_packet, new_packet, payload_len, CHUNK_BYTES};

    let mut packet = new_packet(1, 0);
    let mut carry = Bytes::new();
    // A network failure still delivers whatever arrived before it.
    let mut ended = false;
    let mut failure: Option<String> = None;
    loop {
        fill_packet(&mut packet, &mut carry);
        while payload_len(&packet) < CHUNK_BYTES && carry.is_empty() && !ended {
            match chunks.next().now_or_never() {
                Some(Some(Ok(next))) => {
                    carry = next;
                    fill_packet(&mut packet, &mut carry);
                }
                Some(Some(Err(e))) => {
                    failure = Some(e.to_string());
                    ended = true;
                }
                Some(None) => ended = true,
                None => break,
            }
        }
        if payload_len(&packet) == 0 {
            if ended {
                return failure.map_or(Ok(()), Err);
            }
            match chunks.next().await {
                Some(Ok(next)) => carry = next,
                Some(Err(e)) => return Err(e.to_string()),
                None => return Ok(()),
            }
            continue;
        }
        while !control.try_reserve(payload_len(&packet))? {
            let can_absorb = payload_len(&packet) < CHUNK_BYTES && carry.is_empty() && !ended;
            if can_absorb {
                tokio::select! {
                    changed = control.credit_changed() => changed?,
                    next = chunks.next() => match next {
                        Some(Ok(next)) => {
                            carry = next;
                            fill_packet(&mut packet, &mut carry);
                        }
                        Some(Err(e)) => {
                            failure = Some(e.to_string());
                            ended = true;
                        }
                        None => ended = true,
                    },
                }
            } else {
                control.credit_changed().await?;
            }
        }
        send(std::mem::replace(&mut packet, new_packet(1, 0)))?;
        if ended && carry.is_empty() {
            return failure.map_or(Ok(()), Err);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn ai_http_cancel(
    window: WebviewWindow,
    state: State<'_, AiStreamState>,
    request_id: String,
) -> Result<(), String> {
    state.cancel(window.label(), &request_id);
    Ok(())
}

/// Async so the acknowledgment never rides the main thread, which is where
/// Tauri runs a plain command.
#[tauri::command]
#[specta::specta]
pub async fn ai_http_ack(
    window: WebviewWindow,
    state: State<'_, AiStreamState>,
    request_id: String,
    bytes: u64,
) -> Result<(), String> {
    state.acknowledge(window.label(), &request_id, bytes)
}

#[cfg(test)]
#[path = "net/tests/guarded_provider.rs"]
mod guarded_provider_tests;

#[cfg(test)]
#[path = "tests/net.rs"]
mod tests;
