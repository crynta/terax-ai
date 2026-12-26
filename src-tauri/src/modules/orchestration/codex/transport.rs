use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::net::UnixStream;
use tokio::time::timeout;
use tokio_tungstenite::{client_async, tungstenite::Message, WebSocketStream};

pub(crate) enum Endpoint {
    UserDaemon,
    #[cfg(test)]
    Owned(std::path::PathBuf),
}

impl Endpoint {
    pub async fn connect(&self) -> Result<(Connection, String)> {
        timeout(Duration::from_secs(10), self.open())
            .await
            .map_err(|_| down())?
    }

    async fn open(&self) -> Result<(Connection, String)> {
        let path = match self {
            Self::UserDaemon => std::env::var_os("CODEX_HOME")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| dirs::home_dir().map(|p| p.join(".codex")))
                .ok_or_else(down)?
                .join("app-server-control/app-server-control.sock"),
            #[cfg(test)]
            Self::Owned(path) => path.clone(),
        };
        let socket = UnixStream::connect(&path).await.map_err(|_| {
            error(
                Code::ConnectorDown,
                "The Codex service is not running. Open Codex in a terminal, then try again.",
            )
        })?;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if matches!(self, Self::UserDaemon) {
            let pid = socket
                .peer_cred()
                .ok()
                .and_then(|c| c.pid())
                .unwrap_or_default();
            crate::modules::agent_events::DAEMON_PID
                .store(pid as u32, std::sync::atomic::Ordering::Relaxed);
        }
        let (socket, _) = client_async("ws://localhost/", socket)
            .await
            .map_err(|_| down())?;
        let mut connection = Connection {
            socket,
            serial: 0,
            listing: false,
            events: Default::default(),
            allowed: Default::default(),
        };
        let result=connection.rpc("initialize",json!({
            "clientInfo":{"name":"terax","title":"Terax","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":false}
        })).await?;
        let version = protocol::version(&result)?;
        connection.write(json!({"method":"initialized"})).await?;
        Ok((connection, version))
    }
}

pub(crate) struct Connection {
    pub listing: bool,
    socket: WebSocketStream<UnixStream>,
    serial: u64,
    pub events: std::collections::VecDeque<Value>,
    pub allowed: BTreeSet<String>,
}

impl Connection {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn peer(&self) -> Option<u32> {
        self.socket
            .get_ref()
            .peer_cred()
            .ok()?
            .pid()?
            .try_into()
            .ok()
    }

    pub async fn write(&mut self, v: Value) -> Result<()> {
        timeout(
            Duration::from_secs(10),
            self.socket.send(Message::Text(v.to_string().into())),
        )
        .await
        .map_err(|_| down())?
        .map_err(|_| down())
    }

    pub async fn read(&mut self) -> Result<Value> {
        loop {
            let frame = self
                .socket
                .next()
                .await
                .ok_or_else(down)?
                .map_err(|_| down())?;
            match frame {
                Message::Text(text) => {
                    let Ok(v) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if v["method"].is_null() {
                        return Ok(v);
                    }
                    if self.listing
                        && matches!(
                            v["method"].as_str(),
                            Some(
                                "thread/status/changed"
                                    | "thread/started"
                                    | "thread/name/updated"
                                    | "thread/archived"
                                    | "thread/unarchived"
                                    | "thread/closed"
                            )
                        )
                    {
                        // Discovery only needs invalidation, never event payloads.
                        return Ok(json!({"method":"invalidate"}));
                    }
                    if v["params"]["threadId"]
                        .as_str()
                        .is_some_and(|id| self.allowed.contains(id))
                    {
                        return Ok(v);
                    }
                }
                Message::Close(_) => return Err(down()),
                Message::Ping(_) => self.socket.flush().await.map_err(|_| down())?,
                _ => {}
            }
        }
    }

    // Server requests use an independent id space. Never consume one as an RPC response.
    pub async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.serial += 1;
        let id = self.serial;
        self.write(json!({"id":id,"method":method,"params":params}))
            .await?;
        timeout(Duration::from_secs(20), async {
            loop {
                let mut v = self.read().await?;
                if !v["method"].is_null() {
                    if self.events.len() >= 2048 {
                        return Err(down());
                    }
                    self.events.push_back(v);
                } else if v["id"] == id {
                    if let Some(e) = v.get("error") {
                        let msg = e["message"].as_str().unwrap_or("").to_ascii_lowercase();
                        let code = if method == "turn/steer"
                            && e["code"] == -32600
                            && stale_turn(&msg, params["expectedTurnId"].as_str())
                        {
                            Code::TargetBusyAtPrompt
                        } else if msg.contains("not found") {
                            Code::NotFound
                        } else if msg.contains("trust") {
                            Code::TrustRequired
                        } else {
                            Code::AgentUnavailable
                        };
                        return Err(error(
                            code,
                            format!("Codex refused {method} ({})", e["code"]),
                        ));
                    }
                    return Ok(v["result"].take());
                }
            }
        })
        .await
        .map_err(|_| down())?
    }
}

// Codex 0.179 rejects an inactive turn before accepting input. An unknown
// transport error, even one mentioning the turn, is not permission to retry.
fn stale_turn(message: &str, expected: Option<&str>) -> bool {
    if matches!(message, "no active turn to steer" | "unexpected turn id") {
        return true;
    }
    let Some((wanted, actual)) = message
        .strip_prefix("expected active turn id `")
        .and_then(|s| s.strip_suffix('`'))
        .and_then(|s| s.split_once("` but found `"))
    else {
        return false;
    };
    Some(wanted) == expected
        && wanted != actual
        && valid_thread_id(wanted)
        && valid_thread_id(actual)
}

#[test]
fn stale_turn_rejection_must_match_the_submitted_turn() {
    let a = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";
    let b = "01a282fb-034e-7d33-a2e1-2f67e48f5beb";
    let diagnostic = format!("expected active turn id `{a}` but found `{b}`");
    assert!(stale_turn(&diagnostic, Some(a)));
    assert!(!stale_turn(&diagnostic, Some(b)));
    assert!(!stale_turn(
        &format!("{diagnostic} after disconnect"),
        Some(a)
    ));
}
