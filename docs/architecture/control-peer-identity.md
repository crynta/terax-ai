# Control peer identity

The Unix control transport adds an operating-system identity check before existing
credentials and caller admission. It grants no background consent. TCP remains
available with its existing rights; it returns no authenticated peer identity.
Future background consent must require a verified Unix peer, never a TCP request
ID or token alone.

## Transport and lifetime

The CLI prefers `/tmp/terax-control-<effective uid>/<TCP port>.sock`. The directory
must be a real directory owned by that uid with mode 0700. App instances keep
owning their TCP ports, so their socket names differ without changing descriptors
or older CLI versions. Tokens remain mandatory on both transports. A missing or
refused socket falls back to TCP; rejection after connecting never retries TCP.
An invalid private directory is not used by the CLI; the app refuses to bind in it.
Socket cleanup only removes a refused, user-owned socket or the listener's own
inode on drop. Connects have deadlines; listeners block in accept. There is no
new periodic polling or process monitor.

At accept, macOS reads LOCAL_PEERPID, getpeereid and LOCAL_PEERTOKEN. The kernel's
proc_pidpath_audittoken validates the audit token's process generation, and
PROC_PIDTBSDINFO supplies the start time and parent. Linux reads SO_PEERCRED and
/proc start time, and pins the original connected process with SO_PEERPIDFD.
The pidfd is necessary to distinguish a peer that exited and whose PID was reused
*before* accept; reading the current /proc entry alone cannot prove that case.
Linux kernels without SO_PEERPIDFD (introduced in 6.5), or environments denying
lifetime verification, retain only the legacy TCP transport. The server logs that
limitation; it never substitutes a PID-only authenticated identity.

One shared Channel resolver validates the original peer's lifetime and checks
that the request ID names that peer. After the appropriate pane, app or worker
token is checked, it validates every supplied process claim against ancestors
walked from the peer, then rechecks its lifetime. Existing pane generation,
replay, worker session, Codex call witness and project checks still apply.
Claims can narrow the OS identity; they cannot select another process tree.
The existing held-hook disconnect checks also reject an ended Unix peer.

The identity belongs to the process that established the connection, not to an
individual write. Passing a socket to another process, proxying requests through
an approved process, or injecting code into it is not prevented by peer credentials.
This does not isolate arbitrary code with the same OS privileges. See the
[background consent preflight](background-consent-preflight.md) for the attacker
model; no claim of per-message sender identity is made here.

## Windows equivalent (design only)

Use a local named pipe with an ACL restricted to the intended user and reject
remote clients. Obtain the connected client PID using
GetNamedPipeClientProcessId, open and retain its process handle, and validate
creation time and liveness before checking credentials and caller ancestry.
Account for exit/reuse between connection and opening the handle: a numeric PID
plus the creation time of a replacement process is insufficient. That race needs
an OS-backed connection/lifetime proof before enabling new rights. This change
does not implement the pipe or grant Windows new authority.

## Validation and performance

macOS socket-pair tests cover kernel peer capture, forged PID rejection, altered
start time, altered audit generation, claim narrowing, credential ordering and
a valid pane hook accepted through the same resolver.
The generation tests inject mismatches; they do not force real OS PID reuse.
A 1,000-call peer verification measurement was about 2.5 microseconds per call.
This is the resolver component only, not a hook round trip or proof of no slowdown.

The sandbox refuses TCP and Unix listener binds with EPERM. After committing
175, the owner ran the full nextest suite outside it: 1,909 passed, with clean
clippy. The owner also measured the synthetic hook comparison at 62 microseconds
Unix versus 135 microseconds TCP per call. These are owner-reported macOS results.
Linux runtime validation remains open for the Linux machine; this macOS workspace
did not compile or run the Linux implementation. No native agent was called.

With the repository environment loaded and CARGO_TARGET_DIR set to
`target/background`, run from `src-tauri`:

```sh
cargo nextest run --locked
cargo test -p terax-control-protocol hook_transport_comparison -- --ignored --nocapture
```

The manual comparison reports 100 synthetic TCP versus Unix hook-shaped round
trips, including connect, JSON, fixture token and peer checks. It is not a native
Claude hook-delivery test. Native Claude hook delivery remains unproven; see the
[resumed 174 preflight](background-consent-preflight.md) for its separate execution-boundary blocker.
