//! The `terax-pty` custom URI scheme: the HTTP-shaped edge of the PTY hub.
//!
//! `POST /poll` is held open until output is due; `POST /ack` applies
//! acknowledgements and returns at once. Both carry the stream token from
//! `pty_stream_open` in their binary body (see `wire`).
//!
//! Any frame in the webview can reach this scheme, including a preview iframe
//! showing an arbitrary web page, so a request is admitted (see `gate`) before
//! it may touch the hub: its `Origin` must be the application's own, its body
//! must be of legal size and framing, and its token must be the live one for
//! the requesting webview. Only the page's own frame can invoke the command
//! that issues the token. Responses name the allowed origin, never `*`.
//!
//! Frontend URL (see `convertFileSrc`): `terax-pty://localhost/poll` on
//! macOS and Linux, `http://terax-pty.localhost/poll` on Windows.

use std::sync::Arc;

use tauri::http::{self, header, HeaderValue, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use super::gate::{admit, Admission, AllowedOrigins, Incoming};
use super::hub::{Command, Hub, Reply};
use super::PtyState;

fn http_response(status: u16, body: Vec<u8>, origin: Option<&str>) -> http::Response<Vec<u8>> {
    crate::modules::stream_admission::http_response(
        status,
        body,
        origin,
        "application/octet-stream",
    )
}

struct TauriReply {
    responder: UriSchemeResponder,
    origin: Option<Arc<str>>,
}

impl Reply for TauriReply {
    fn send(self: Box<Self>, status: u16, body: Vec<u8>) {
        self.responder
            .respond(http_response(status, body, self.origin.as_deref()));
    }
}

/// Registered with `register_asynchronous_uri_scheme_protocol("terax-pty", ..)`.
/// Runs on the webview's main thread, so it only admits and enqueues; the
/// hub thread does the work and answers through the responder.
pub fn stream_protocol<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: http::Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = ctx.app_handle();
    let Some(state) = app.try_state::<PtyState>() else {
        responder.respond(http_response(
            503,
            b"PTY transport unavailable".to_vec(),
            None,
        ));
        return;
    };
    let origins = state.origins.get_or_init(|| {
        AllowedOrigins::for_app(
            app.config().build.dev_url.as_ref(),
            tauri::is_dev(),
            cfg!(windows),
        )
    });
    dispatch(
        &state.hub,
        origins,
        &Incoming {
            label: ctx.webview_label(),
            method: request.method(),
            path: request.uri().path(),
            origin: request
                .headers()
                .get(header::ORIGIN)
                .map(HeaderValue::as_bytes),
            body: request.body(),
        },
        |origin| Box::new(TauriReply { responder, origin }),
    );
}

/// Answers refusals here and hands only admitted requests to the hub, so a
/// request that is not allowed never wakes its thread.
fn dispatch(
    hub: &Hub,
    origins: &AllowedOrigins,
    incoming: &Incoming<'_>,
    reply: impl FnOnce(Option<Arc<str>>) -> Box<dyn Reply>,
) {
    match admit(origins, hub.tokens(), incoming) {
        Admission::Preflight { origin } => {
            reply(Some(origin)).send(StatusCode::NO_CONTENT.as_u16(), Vec::new());
        }
        Admission::Reject {
            status,
            message,
            origin,
        } => reply(origin).send(status.as_u16(), message.as_bytes().to_vec()),
        Admission::Forward {
            endpoint,
            request,
            origin,
        } => hub.submit(Command::Request {
            label: Arc::from(incoming.label),
            endpoint,
            request,
            reply: reply(Some(origin)),
        }),
    }
}

#[cfg(test)]
#[path = "tests/protocol.rs"]
mod tests;
