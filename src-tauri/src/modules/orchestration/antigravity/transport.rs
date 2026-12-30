//! Stdio ndjson JSON-RPC transport for the unmodified `agy acp` server.
use super::*;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

const INIT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn resolve_binary() -> Option<PathBuf> {
    crate::modules::lsp::env::resolve_binary("agy")
}

pub(super) fn acp_command(binary: &Path, read_only: bool, cwd: Option<&str>) -> Command {
    let mut cmd = Command::new(binary);
    cmd.args(["acp", "--stdio"]);
    if read_only {
        cmd.arg("--sandbox");
    }
    if let Some(dir) = cwd.filter(|d| !d.is_empty()) {
        cmd.args(["--add-dir", dir]);
        cmd.current_dir(dir);
    }
    let overlay = crate::modules::lsp::env::server_env_overlay();
    cmd.envs(overlay.iter())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // Child ACP sessions must not inherit one pane's identity.
    for name in std::env::vars_os()
        .map(|(name, _)| name)
        .chain(overlay.keys().map(Into::into))
        .filter(|name| name.to_string_lossy().starts_with("TERAX_"))
    {
        cmd.env_remove(name);
    }
    cmd
}

fn take_frame(buf: &mut Vec<u8>, scan_from: &mut usize) -> Result<Option<Value>> {
    loop {
        let start = (*scan_from).min(buf.len());
        let Some(rel) = buf[start..].iter().position(|&b| b == b'\n') else {
            *scan_from = buf.len();
            if buf.len() > MAX_LINE_BYTES {
                return Err(error(
                    Code::ConnectorDown,
                    "agy acp frame exceeded size limit",
                ));
            }
            return Ok(None);
        };
        let end = start + rel;
        let raw: Vec<u8> = buf.drain(..=end).collect();
        *scan_from = 0;
        if raw.len() > MAX_LINE_BYTES {
            return Err(error(
                Code::ConnectorDown,
                "agy acp frame exceeded size limit",
            ));
        }
        let line = std::str::from_utf8(&raw)
            .map_err(|e| error(Code::ConnectorDown, format!("Invalid agy acp UTF-8: {e}")))?
            .trim();
        if line.is_empty() {
            continue;
        }
        let parsed = serde_json::from_str::<Value>(line)
            .map_err(|e| error(Code::ConnectorDown, format!("Invalid agy acp JSON: {e}")))?;
        return Ok(Some(parsed));
    }
}

fn finish_eof(buf: &mut Vec<u8>) -> Result<Option<Value>> {
    if buf.is_empty() {
        return Ok(None);
    }
    let raw = std::mem::take(buf);
    if raw.len() > MAX_LINE_BYTES {
        return Err(error(
            Code::ConnectorDown,
            "agy acp frame exceeded size limit",
        ));
    }
    let line = std::str::from_utf8(&raw)
        .map_err(|e| error(Code::ConnectorDown, format!("Invalid agy acp UTF-8: {e}")))?
        .trim();
    if line.is_empty() {
        return Ok(None);
    }
    let parsed = serde_json::from_str::<Value>(line)
        .map_err(|e| error(Code::ConnectorDown, format!("Invalid agy acp JSON: {e}")))?;
    Ok(Some(parsed))
}

pub(super) struct Process {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    next_id: u64,
    // Retained across cancelled select! polls so partial frames are never dropped.
    buf: Vec<u8>,
    scan_from: usize,
}

impl Process {
    pub(super) async fn spawn(binary: &Path, read_only: bool, cwd: Option<&str>) -> Result<Self> {
        let mut child = acp_command(binary, read_only, cwd)
            .spawn()
            .map_err(|e| error(Code::NotInstalled, format!("Could not start agy acp: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| error(Code::ConnectorDown, "agy acp stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| error(Code::ConnectorDown, "agy acp stdout unavailable"))?;
        Ok(Self {
            child,
            stdin,
            stdout,
            next_id: 1,
            buf: Vec::new(),
            scan_from: 0,
        })
    }

    pub(super) fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub(super) async fn send(&mut self, msg: &Value) -> Result<()> {
        let mut buf = serde_json::to_vec(msg).map_err(|e| error(Code::Internal, e.to_string()))?;
        buf.push(b'\n');
        self.stdin
            .write_all(&buf)
            .await
            .map_err(|e| error(Code::ConnectorDown, format!("agy acp write failed: {e}")))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| error(Code::ConnectorDown, format!("agy acp flush failed: {e}")))
    }

    pub(super) async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
        .await
    }

    pub(super) async fn read(&mut self) -> Result<Option<Value>> {
        loop {
            if let Some(frame) = take_frame(&mut self.buf, &mut self.scan_from)? {
                return Ok(Some(frame));
            }
            // read_buf appends in place and is cancellation-safe under tokio::select!.
            let n = self
                .stdout
                .read_buf(&mut self.buf)
                .await
                .map_err(|e| error(Code::ConnectorDown, format!("agy acp read failed: {e}")))?;
            if n == 0 {
                self.scan_from = 0;
                return finish_eof(&mut self.buf);
            }
        }
    }

    pub(super) async fn initialize(&mut self) -> Result<String> {
        let id = self.alloc_id();
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false
                },
                "clientInfo": {
                    "name": "terax",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        }))
        .await?;
        let reply = timeout(INIT_TIMEOUT, async {
            loop {
                let Some(msg) = self.read().await? else {
                    return Err(error(
                        Code::ConnectorDown,
                        "agy acp exited before answering initialize",
                    ));
                };
                if msg.get("id").and_then(Value::as_u64) == Some(id) {
                    if let Some(err) = msg.get("error") {
                        let text = err["message"]
                            .as_str()
                            .unwrap_or("initialize rejected")
                            .to_owned();
                        return Err(error(Code::ConnectorDown, text));
                    }
                    let version = msg["result"]["agentInfo"]["version"]
                        .as_str()
                        .unwrap_or("unknown")
                        .to_owned();
                    return Ok(version);
                }
            }
        })
        .await
        .map_err(|_| error(Code::ConnectorDown, "agy acp initialize timed out"))??;
        Ok(reply)
    }

    pub(super) async fn kill(&mut self) {
        let _ = self.child.kill().await;
    }
}

pub(super) async fn probe(binary: &Path) -> Result<String> {
    let mut proc = Process::spawn(binary, true, None).await?;
    let version = proc.initialize().await;
    proc.kill().await;
    version
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_preserves_partial_frames_and_handles_edges() {
        let mut buf = Vec::new();
        let mut scan_from = 0;

        // Split frame across two reads.
        buf.extend_from_slice(br#"{"id":1,"ok":"#);
        assert_eq!(take_frame(&mut buf, &mut scan_from).unwrap(), None);
        assert_eq!(scan_from, buf.len());
        buf.extend_from_slice(b"true}\n");
        assert_eq!(
            take_frame(&mut buf, &mut scan_from).unwrap(),
            Some(json!({ "id": 1, "ok": true }))
        );
        assert!(buf.is_empty());
        assert_eq!(scan_from, 0);

        // Blank lines skipped and two frames in one read drained in order.
        buf.extend_from_slice(b"\n  \n{\"n\":1}\n{\"n\":2}\n");
        assert_eq!(
            take_frame(&mut buf, &mut scan_from).unwrap(),
            Some(json!({ "n": 1 }))
        );
        assert_eq!(
            take_frame(&mut buf, &mut scan_from).unwrap(),
            Some(json!({ "n": 2 }))
        );
        assert_eq!(take_frame(&mut buf, &mut scan_from).unwrap(), None);

        // EOF tail without trailing newline, then empty EOF.
        buf.extend_from_slice(br#"{"tail":true}"#);
        assert_eq!(
            finish_eof(&mut buf).unwrap(),
            Some(json!({ "tail": true }))
        );
        assert_eq!(finish_eof(&mut buf).unwrap(), None);

        // Oversize frame rejected.
        buf = vec![b'x'; MAX_LINE_BYTES + 1];
        scan_from = 0;
        assert!(take_frame(&mut buf, &mut scan_from).is_err());
    }
}
