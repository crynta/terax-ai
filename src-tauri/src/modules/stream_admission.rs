use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use tauri::http::{self, header, HeaderValue, Method, StatusCode};
use tauri::Url;

/// The stream token of each webview, published by the hub thread (which owns
/// issuing and revoking them) so request handlers can reject a missing or
/// stale token without a round trip to it.
#[derive(Default)]
pub(crate) struct StreamTokens {
    by_label: RwLock<HashMap<Arc<str>, u64>>,
}

impl StreamTokens {
    pub fn publish(&self, label: &Arc<str>, token: u64) {
        self.by_label
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(label.clone(), token);
    }

    pub fn revoke(&self, label: &str) {
        self.by_label
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(label);
    }

    pub fn authorizes(&self, label: &str, token: u64) -> bool {
        self.by_label
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(label)
            .is_some_and(|issued| ct_eq(*issued, token))
    }
}

/// Branch-free equality, so the comparison time does not depend on how many
/// leading bits of a guess are right.
pub(crate) fn ct_eq(a: u64, b: u64) -> bool {
    let diff = std::hint::black_box(a ^ b);
    (diff | diff.wrapping_neg()) >> 63 == 0
}

/// The origins the application's own pages are served from. A request from any
/// other origin (a preview iframe, a page the user browsed to) is refused, and
/// a response only ever names one of these in `Access-Control-Allow-Origin`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AllowedOrigins {
    pub(crate) origins: Vec<Arc<str>>,
}

impl AllowedOrigins {
    /// Mirrors how Tauri derives the window origin: the dev server's origin in
    /// a dev build, otherwise `tauri://localhost`, or `{http,https}://tauri.localhost`
    /// on Windows (the scheme depends on `useHttpsScheme`, so both are allowed).
    pub fn for_app(dev_url: Option<&Url>, dev: bool, windows: bool) -> Self {
        let dev_origin = dev_url
            .filter(|_| dev)
            .and_then(|url| Some(format!("{}://{}{}", url.scheme(), url.host()?, port(url))));
        let origins = match dev_origin {
            Some(origin) => vec![origin],
            None if windows => vec![
                "http://tauri.localhost".to_string(),
                "https://tauri.localhost".to_string(),
            ],
            None => vec!["tauri://localhost".to_string()],
        };
        Self {
            origins: origins.into_iter().map(Arc::from).collect(),
        }
    }

    /// The origin to name in the response, or `None` when the request must be
    /// refused. A request without an `Origin` header is not a cross-origin
    /// browser request (browsers always attach one to a POST), so the token
    /// alone authorizes it, and the response names the application's own
    /// origin, which is what a browser enforcing CORS on it would compare.
    pub fn check(&self, header: Option<&[u8]>) -> Option<Arc<str>> {
        match header {
            None => self.origins.first().cloned(),
            Some(value) => self
                .origins
                .iter()
                .find(|origin| origin.as_bytes() == value)
                .cloned(),
        }
    }
}

fn port(url: &Url) -> String {
    url.port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default()
}

/// One request as the scheme handler sees it.
pub(crate) struct Incoming<'a> {
    pub label: &'a str,
    pub method: &'a Method,
    pub path: &'a str,
    pub origin: Option<&'a [u8]>,
    pub body: &'a [u8],
}

/// What to do with a request. `origin` is what the response may name in
/// `Access-Control-Allow-Origin`; a refused request names none.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Admission<E, T> {
    Preflight {
        origin: Arc<str>,
    },
    Forward {
        endpoint: E,
        request: T,
        origin: Arc<str>,
    },
    Reject {
        status: StatusCode,
        message: &'static str,
        origin: Option<Arc<str>>,
    },
}

fn reject<E, T>(status: StatusCode, message: &'static str) -> Admission<E, T> {
    Admission::Reject {
        status,
        message,
        origin: None,
    }
}

pub(crate) fn admit<E, T>(
    origins: &AllowedOrigins,
    tokens: &StreamTokens,
    incoming: &Incoming<'_>,
    route: impl FnOnce(&str) -> Option<E>,
    decode: impl FnOnce(&[u8]) -> Result<(u64, T), &'static str>,
    max_body: usize,
    unknown_endpoint: &'static str,
) -> Admission<E, T> {
    // First, and for every method: a foreign page learns nothing about the
    // scheme, not even which routes exist.
    let Some(origin) = origins.check(incoming.origin) else {
        return reject(StatusCode::FORBIDDEN, "origin is not allowed");
    };
    let refuse = |status, message| Admission::Reject {
        status,
        message,
        origin: Some(origin.clone()),
    };
    let preflight = incoming.method == Method::OPTIONS;
    if preflight {
        return Admission::Preflight { origin };
    }
    let Some(endpoint) = route(incoming.path) else {
        return refuse(StatusCode::NOT_FOUND, unknown_endpoint);
    };
    if incoming.method != Method::POST {
        return refuse(StatusCode::METHOD_NOT_ALLOWED, "only POST is allowed");
    }
    if incoming.body.len() > max_body {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "request body is too large");
    }
    let (token, request) = match decode(incoming.body) {
        Ok(request) => request,
        Err(error) => return refuse(StatusCode::BAD_REQUEST, error),
    };
    if !tokens.authorizes(incoming.label, token) {
        return refuse(StatusCode::FORBIDDEN, "stale or missing stream token");
    }
    Admission::Forward {
        endpoint,
        request,
        origin,
    }
}

pub(crate) fn http_response(
    status: u16,
    body: Vec<u8>,
    origin: Option<&str>,
    success_content_type: &str,
) -> http::Response<Vec<u8>> {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    if status == StatusCode::NO_CONTENT {
        // The hub never answers 204; it is the CORS preflight verdict.
        return preflight_response(origin);
    }
    let content_type = if status == StatusCode::OK {
        success_content_type
    } else {
        "text/plain"
    };
    cors(
        http::Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, content_type)
            // Output is one-shot: never cached, never sniffed.
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        origin,
    )
    .body(body)
    .expect("static response headers are valid")
}

fn preflight_response(origin: Option<&str>) -> http::Response<Vec<u8>> {
    let builder = http::Response::builder().status(StatusCode::NO_CONTENT);
    let builder = if origin.is_some() {
        builder
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "POST, OPTIONS")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
            .header(header::ACCESS_CONTROL_MAX_AGE, "600")
    } else {
        builder
    };
    cors(builder, origin)
        .body(Vec::new())
        .expect("static response headers are valid")
}

/// Names the allowed origin (never `*`) and says the answer depends on it. A
/// refused request names none, so a browser will not hand its answer to a page.
fn cors(builder: http::response::Builder, origin: Option<&str>) -> http::response::Builder {
    let builder = builder.header(header::VARY, "Origin");
    match origin.map(HeaderValue::from_str) {
        Some(Ok(value)) => builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, value),
        _ => builder,
    }
}

pub(crate) const TOKEN_UNAVAILABLE: &str =
    "the operating system could not supply random bytes, so the PTY stream cannot be opened securely";

/// An unguessable non-zero token from the given entropy source. There is no
/// fallback: a token derived from the clock could be predicted by another
/// frame, so failing to get randomness refuses the stream.
pub(crate) fn random_token<E>(
    mut fill: impl FnMut(&mut [u8]) -> Result<(), E>,
) -> Result<u64, &'static str> {
    // A zero token is only ever a bug (the wire's "no token"), 2^-64 per draw.
    for _ in 0..4 {
        let mut bytes = [0u8; 8];
        fill(&mut bytes).map_err(|_| TOKEN_UNAVAILABLE)?;
        let token = u64::from_le_bytes(bytes);
        if token != 0 {
            return Ok(token);
        }
    }
    Err(TOKEN_UNAVAILABLE)
}

pub(crate) fn os_token() -> Result<u64, &'static str> {
    random_token(getrandom::fill)
}
