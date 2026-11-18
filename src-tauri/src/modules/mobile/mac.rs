//! The MenuTools link: `mac.*` phone requests are answered natively by asking
//! MenuTools over its private Unix socket. Requests are rebuilt from validated
//! fields, so the phone can never pass arbitrary JSON through, and the socket
//! path is fixed here, never taken from the request.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

pub const STATUS_METHOD: &str = "mac.status";
pub const ACTION_METHOD: &str = "mac.action";
const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// Agent alerts wait on this answer, so it stays short.
const REST_TIMEOUT: Duration = Duration::from_secs(1);
const ACTION_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_REPLY: usize = 1024 * 1024;
const MAX_ERROR_CHARS: usize = 300;
const DURATIONS: &[u64] = &[0, 15, 30, 60, 120, 300];

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    NotRunning,
    Invalid(String),
    Refused(String),
    Broken(String),
}

impl Failure {
    pub fn status(&self) -> u16 {
        match self {
            Failure::Unavailable | Failure::NotRunning => 503,
            Failure::Invalid(_) | Failure::Refused(_) => 400,
            Failure::Broken(_) => 502,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Failure::Unavailable => "The MenuTools link is only available on macOS.".into(),
            Failure::NotRunning => "MenuTools is not running.".into(),
            Failure::Invalid(detail) | Failure::Refused(detail) => detail.clone(),
            Failure::Broken(detail) => format!("MenuTools did not answer properly: {detail}"),
        }
    }
}

pub fn is_mac_method(method: &str) -> bool {
    method == STATUS_METHOD || method == ACTION_METHOD
}

/// Builds the line sent to MenuTools from a phone request, keeping only the
/// fields MenuTools understands.
pub fn build_request(method: &str, params: &Value) -> Result<(Value, Duration), Failure> {
    match method {
        STATUS_METHOD => match params.get("refresh") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => {
                Ok((json!({ "method": "status" }), STATUS_TIMEOUT))
            }
            // A refresh re-reads sessions and waits for the network check, so it may take longer.
            Some(Value::Bool(true)) => Ok((
                json!({ "method": "status", "params": { "refresh": true } }),
                ACTION_TIMEOUT,
            )),
            Some(_) => Err(Failure::Invalid("refresh must be true or false".into())),
        },
        ACTION_METHOD => Ok((
            json!({ "method": "action", "params": validate_action(params)? }),
            ACTION_TIMEOUT,
        )),
        _ => Err(Failure::Invalid("unknown method".into())),
    }
}

fn flag(params: &Value) -> Result<bool, Failure> {
    params
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| Failure::Invalid("on must be true or false".into()))
}

fn validate_action(params: &Value) -> Result<Value, Failure> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::Invalid("missing action name".into()))?;
    match name {
        "lock" => Ok(json!({ "name": "lock" })),
        "rest" | "lowPower" | "sleepWhenDone" | "wakeWhenDone" => {
            Ok(json!({ "name": name, "on": flag(params)? }))
        }
        // The alarm only starts when MenuTools sees every session done; the phone may stop it.
        "alarm" => match flag(params)? {
            false => Ok(json!({ "name": "alarm", "on": false })),
            true => Err(Failure::Invalid("the alarm can only be stopped".into())),
        },
        "awake" | "lid" => {
            let on = flag(params)?;
            let minutes = match params.get("minutes") {
                None | Some(Value::Null) => 0,
                Some(value) => value
                    .as_u64()
                    .filter(|minutes| DURATIONS.contains(minutes))
                    .ok_or_else(|| {
                        Failure::Invalid("minutes must be 0, 15, 30, 60, 120 or 300".into())
                    })?,
            };
            Ok(json!({ "name": name, "on": on, "minutes": if on { minutes } else { 0 } }))
        }
        _ => Err(Failure::Invalid("unknown action".into())),
    }
}

/// Reads MenuTools' answer: `{ok:true,result}` or `{ok:false,error}`.
pub fn parse_reply(line: &[u8]) -> Result<Value, Failure> {
    let reply: Value = serde_json::from_slice(line)
        .map_err(|_| Failure::Broken("the reply is not JSON".into()))?;
    match reply.get("ok").and_then(Value::as_bool) {
        Some(true) => reply
            .get("result")
            .cloned()
            .ok_or_else(|| Failure::Broken("the reply has no result".into())),
        Some(false) => {
            let error = reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("MenuTools refused the request")
                .trim();
            Err(Failure::Refused(
                error.chars().take(MAX_ERROR_CHARS).collect(),
            ))
        }
        None => Err(Failure::Broken("the reply has no ok field".into())),
    }
}

pub fn socket_path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join("Library/Application Support/MenuTools/terax.sock"))
}

/// Answers a `mac.*` method, or `None` for any other method. Blocks for up to
/// the action timeout; call it off the async runtime.
pub fn handle(method: &str, params: &Value) -> Option<Result<Value, Failure>> {
    if !is_mac_method(method) {
        return None;
    }
    Some(
        build_request(method, params).and_then(|(request, timeout)| {
            if !cfg!(target_os = "macos") {
                return Err(Failure::Unavailable);
            }
            let path = socket_path().ok_or(Failure::NotRunning)?;
            call(&path, &request, timeout)
        }),
    )
}

/// Whether MenuTools' Rest mode is on, so agent alerts stay silent while the
/// display is off. False when MenuTools is not running or does not answer.
pub fn rest_active() -> bool {
    cfg!(target_os = "macos") && socket_path().is_some_and(|path| rest_active_at(&path))
}

fn rest_active_at(path: &Path) -> bool {
    call(path, &json!({ "method": "status" }), REST_TIMEOUT).is_ok_and(|status| is_resting(&status))
}

fn is_resting(status: &Value) -> bool {
    status.pointer("/power/rest/on").and_then(Value::as_bool) == Some(true)
}

/// MenuTools' Wake-me-when-done switch as a status reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AfterDone {
    /// Wake me when done is armed: the alarm may start without any phone asking.
    pub wake: bool,
    /// The alarm is ringing now.
    pub alarm: bool,
}

impl AfterDone {
    /// Anything worth watching from a background thread.
    pub fn active(self) -> bool {
        self.wake || self.alarm
    }
}

pub fn after_done(status: &Value) -> AfterDone {
    let flag = |key: &str| {
        status
            .pointer(&format!("/power/afterDone/{key}"))
            .and_then(Value::as_bool)
            == Some(true)
    };
    AfterDone {
        wake: flag("wake"),
        alarm: flag("alarm"),
    }
}

/// One plain status read, for the alarm watcher.
pub fn status_now() -> Result<Value, Failure> {
    if !cfg!(target_os = "macos") {
        return Err(Failure::Unavailable);
    }
    let path = socket_path().ok_or(Failure::NotRunning)?;
    call(&path, &json!({ "method": "status" }), STATUS_TIMEOUT)
}

#[cfg(unix)]
pub fn call(path: &Path, request: &Value, timeout: Duration) -> Result<Value, Failure> {
    use std::io::ErrorKind;
    use std::os::unix::net::UnixStream;

    let mut stream = UnixStream::connect(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => Failure::NotRunning,
        _ => Failure::Broken(error.to_string()),
    })?;
    let broken = |error: std::io::Error| Failure::Broken(error.to_string());
    stream.set_read_timeout(Some(timeout)).map_err(broken)?;
    stream.set_write_timeout(Some(timeout)).map_err(broken)?;
    let mut line = request.to_string().into_bytes();
    line.push(b'\n');
    stream.write_all(&line).map_err(broken)?;
    let mut reply = Vec::new();
    BufReader::new(stream.take(MAX_REPLY as u64 + 1))
        .read_until(b'\n', &mut reply)
        .map_err(broken)?;
    if reply.len() > MAX_REPLY {
        return Err(Failure::Broken("the reply is too large".into()));
    }
    if reply.last() != Some(&b'\n') {
        return Err(Failure::Broken("the reply ended early".into()));
    }
    parse_reply(&reply)
}

#[cfg(not(unix))]
pub fn call(_path: &Path, _request: &Value, _timeout: Duration) -> Result<Value, Failure> {
    Err(Failure::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(params: Value) -> Result<Value, Failure> {
        build_request(ACTION_METHOD, &params).map(|(request, _)| request)
    }

    #[test]
    fn actions_are_rebuilt_from_validated_fields() {
        assert_eq!(
            action(json!({ "name": "lock", "extra": "x" })).unwrap(),
            json!({ "method": "action", "params": { "name": "lock" } })
        );
        assert_eq!(
            action(json!({ "name": "rest", "on": true, "path": "/etc" })).unwrap(),
            json!({ "method": "action", "params": { "name": "rest", "on": true } })
        );
        assert_eq!(
            action(json!({ "name": "awake", "on": true, "minutes": 60 })).unwrap(),
            json!({ "method": "action", "params": { "name": "awake", "on": true, "minutes": 60 } })
        );
        assert_eq!(
            action(json!({ "name": "lid", "on": false, "minutes": 999 })).unwrap_err(),
            Failure::Invalid("minutes must be 0, 15, 30, 60, 120 or 300".into())
        );
        assert_eq!(
            action(json!({ "name": "lid", "on": false, "minutes": 15 })).unwrap(),
            json!({ "method": "action", "params": { "name": "lid", "on": false, "minutes": 0 } })
        );
        assert_eq!(
            action(json!({ "name": "awake", "on": true })).unwrap(),
            json!({ "method": "action", "params": { "name": "awake", "on": true, "minutes": 0 } })
        );
        assert_eq!(
            build_request(STATUS_METHOD, &json!({ "anything": 1 }))
                .unwrap()
                .0,
            json!({ "method": "status" })
        );
        let (refresh, timeout) =
            build_request(STATUS_METHOD, &json!({ "refresh": true, "path": "/etc" })).unwrap();
        assert_eq!(
            refresh,
            json!({ "method": "status", "params": { "refresh": true } })
        );
        assert_eq!(timeout, ACTION_TIMEOUT);
        assert_eq!(
            build_request(STATUS_METHOD, &json!({ "refresh": false }))
                .unwrap()
                .0,
            json!({ "method": "status" })
        );
        assert!(build_request(STATUS_METHOD, &json!({ "refresh": "yes" })).is_err());
    }

    #[test]
    fn after_done_switches_pass_through_and_the_alarm_only_stops() {
        assert_eq!(
            action(json!({ "name": "wakeWhenDone", "on": true, "minutes": 60 })).unwrap(),
            json!({ "method": "action", "params": { "name": "wakeWhenDone", "on": true } })
        );
        assert_eq!(
            action(json!({ "name": "sleepWhenDone", "on": false })).unwrap(),
            json!({ "method": "action", "params": { "name": "sleepWhenDone", "on": false } })
        );
        assert_eq!(
            action(json!({ "name": "alarm", "on": false })).unwrap(),
            json!({ "method": "action", "params": { "name": "alarm", "on": false } })
        );
    }

    #[test]
    fn after_done_is_read_from_the_status_and_anything_else_reads_as_quiet() {
        let ringing =
            json!({ "power": { "afterDone": { "sleep": false, "wake": false, "alarm": true } } });
        assert_eq!(
            after_done(&ringing),
            AfterDone {
                wake: false,
                alarm: true
            }
        );
        assert!(after_done(&ringing).active());
        let armed = json!({ "power": { "afterDone": { "wake": true, "alarm": false } } });
        assert_eq!(
            after_done(&armed),
            AfterDone {
                wake: true,
                alarm: false
            }
        );
        assert!(!after_done(&json!({ "power": {} })).active());
        assert!(!after_done(&json!({ "power": { "afterDone": { "wake": "yes" } } })).active());
    }

    #[test]
    fn bad_actions_are_refused_before_reaching_menutools() {
        for params in [
            json!({}),
            json!({ "name": "shutdown" }),
            json!({ "name": "vpn", "on": true }),
            json!({ "name": "rest" }),
            json!({ "name": "lowPower", "on": "yes" }),
            json!({ "name": "alarm", "on": true }),
            json!({ "name": "sleepWhenDone" }),
            json!({ "name": "awake", "on": true, "minutes": -15 }),
            json!({ "name": "awake", "on": true, "minutes": 15.5 }),
            json!("lock"),
        ] {
            assert!(
                matches!(action(params.clone()), Err(Failure::Invalid(_))),
                "{params}"
            );
        }
        assert!(matches!(
            build_request("mac.shell", &json!({})),
            Err(Failure::Invalid(_))
        ));
        assert!(is_mac_method("mac.status"));
        assert!(!is_mac_method("screen"));
        assert!(handle("screen", &json!({})).is_none());
    }

    #[test]
    fn replies_map_to_results_and_errors() {
        assert_eq!(
            parse_reply(br#"{"ok":true,"result":{"version":1}}"#).unwrap(),
            json!({ "version": 1 })
        );
        assert_eq!(
            parse_reply(br#"{"ok":false,"error":" Closed-lid needs the helper "}"#).unwrap_err(),
            Failure::Refused("Closed-lid needs the helper".into())
        );
        assert!(matches!(parse_reply(b"nope"), Err(Failure::Broken(_))));
        assert!(matches!(
            parse_reply(br#"{"ok":true}"#),
            Err(Failure::Broken(_))
        ));
        assert!(matches!(
            parse_reply(br#"{"result":1}"#),
            Err(Failure::Broken(_))
        ));
        assert_eq!(Failure::NotRunning.status(), 503);
        assert_eq!(Failure::Refused("x".into()).status(), 400);
        assert_eq!(Failure::Broken("x".into()).status(), 502);
    }

    #[cfg(unix)]
    mod socket {
        use super::super::*;
        use std::os::unix::net::UnixListener;
        use std::thread;

        /// Serves one connection: checks the request line, then writes `reply`.
        fn serve_once(reply: Vec<u8>) -> (tempfile::TempDir, PathBuf, thread::JoinHandle<String>) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("t.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let handle = thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let mut stream = stream;
                stream.write_all(&reply).unwrap();
                line
            });
            (dir, path, handle)
        }

        #[test]
        fn status_round_trip() {
            let (_dir, path, server) =
                serve_once(b"{\"ok\":true,\"result\":{\"version\":1,\"sessions\":[]}}\n".to_vec());
            let result = call(&path, &json!({ "method": "status" }), STATUS_TIMEOUT).unwrap();
            assert_eq!(result["version"], 1);
            assert_eq!(server.join().unwrap(), "{\"method\":\"status\"}\n");
        }

        #[test]
        fn action_round_trip_and_refusal() {
            let (request, timeout) =
                build_request(ACTION_METHOD, &json!({ "name": "lowPower", "on": true })).unwrap();
            let (_dir, path, server) = serve_once(
                b"{\"ok\":false,\"error\":\"Low Power Mode needs the helper\"}\n".to_vec(),
            );
            assert_eq!(
                call(&path, &request, timeout).unwrap_err(),
                Failure::Refused("Low Power Mode needs the helper".into())
            );
            let sent: Value = serde_json::from_str(server.join().unwrap().trim()).unwrap();
            assert_eq!(sent["params"], json!({ "name": "lowPower", "on": true }));
        }

        #[test]
        fn malformed_truncated_and_oversized_replies_are_rejected() {
            let (_dir, path, server) = serve_once(b"not json\n".to_vec());
            assert!(matches!(
                call(&path, &json!({ "method": "status" }), STATUS_TIMEOUT),
                Err(Failure::Broken(_))
            ));
            server.join().unwrap();

            let (_dir, path, server) = serve_once(b"{\"ok\":true,\"result\":{}}".to_vec());
            assert_eq!(
                call(&path, &json!({ "method": "status" }), STATUS_TIMEOUT).unwrap_err(),
                Failure::Broken("the reply ended early".into())
            );
            server.join().unwrap();

            let (_dir, path, server) = serve_once(vec![b'a'; MAX_REPLY + 10]);
            assert_eq!(
                call(&path, &json!({ "method": "status" }), STATUS_TIMEOUT).unwrap_err(),
                Failure::Broken("the reply is too large".into())
            );
            let _ = server.join();
        }

        #[test]
        fn rest_is_read_from_the_status_and_anything_else_reads_as_not_resting() {
            let (_dir, path, server) = serve_once(
                b"{\"ok\":true,\"result\":{\"power\":{\"rest\":{\"on\":true}}}}\n".to_vec(),
            );
            assert!(rest_active_at(&path));
            assert_eq!(server.join().unwrap(), "{\"method\":\"status\"}\n");

            let (_dir, path, server) = serve_once(
                b"{\"ok\":true,\"result\":{\"power\":{\"rest\":{\"on\":false}}}}\n".to_vec(),
            );
            assert!(!rest_active_at(&path));
            server.join().unwrap();

            let (_dir, path, server) = serve_once(b"{\"ok\":false,\"error\":\"x\"}\n".to_vec());
            assert!(!rest_active_at(&path));
            server.join().unwrap();

            let dir = tempfile::tempdir().unwrap();
            assert!(!rest_active_at(&dir.path().join("missing.sock")));
            assert!(!is_resting(
                &json!({ "power": { "rest": { "on": "yes" } } })
            ));
            assert!(!is_resting(&json!({})));
        }

        #[test]
        fn a_missing_or_dead_socket_means_menutools_is_not_running() {
            let dir = tempfile::tempdir().unwrap();
            let missing = dir.path().join("missing.sock");
            assert_eq!(
                call(&missing, &json!({ "method": "status" }), STATUS_TIMEOUT).unwrap_err(),
                Failure::NotRunning
            );
            let dead = dir.path().join("dead.sock");
            drop(UnixListener::bind(&dead).unwrap());
            assert!(dead.exists());
            assert_eq!(
                call(&dead, &json!({ "method": "status" }), STATUS_TIMEOUT).unwrap_err(),
                Failure::NotRunning
            );
        }

        #[test]
        fn a_silent_server_times_out() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("slow.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let server = thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                thread::sleep(Duration::from_millis(400));
                drop(stream);
            });
            assert!(matches!(
                call(
                    &path,
                    &json!({ "method": "status" }),
                    Duration::from_millis(100)
                ),
                Err(Failure::Broken(_))
            ));
            server.join().unwrap();
        }
    }
}
