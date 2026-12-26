# CLI control plane

This guide elaborates on `TERAX.md`. If anything here conflicts with `TERAX.md`, `TERAX.md` wins.

## Current surface

Terax bundles a small Rust client internally named `terax-cli`. Native terminal panes expose it as the public `terax` command:

```text
terax <file> [--line <n>] [--no-focus] [--json]
terax open <file> [--line <n>] [--no-focus] [--json]
terax ping [--json]
terax capabilities [--json]
terax identify [--json]
terax hook <agent> <event>
```

The app must already be running. A command launched inside a Terax pane targets that pane's space, even if another space or tab has UI focus. An external client without pane context falls back to the active UI context.

`terax hook` is the entry point agent hooks call. It reads the hook JSON from stdin and delivers it with `TERAX_PANE_ID`. It does nothing outside a Terax pane, never exits non-zero, and prints `{}` unless it is returning a permission decision. `TERAX_HOOK_TIMEOUT` (seconds, default 600, at most 900) bounds how long it waits for a decision, `TERAX_HOOK_WAIT=0` disables waiting, and `TERAX_HOOK_DEBUG=1` prints why a delivery failed to stderr.

## Components

- `src-tauri/crates/terax-control-protocol` contains dependency-light request, response, error, descriptor, and method types shared by the app and CLI.
- `src-tauri/crates/terax-cli` contains the standalone console client. It intentionally avoids Clap, Tokio, reqwest, and Tauri.
- `src-tauri/src/modules/control.rs` owns endpoint discovery, authentication, message limits, concurrency limits, timeouts, path canonicalization, and request routing.
- `src-tauri/src/modules/workspace_state/mod.rs` resolves the caller pane or active UI context against all spaces. `web/src/features/control/bridge.ts` opens the authorized file and replies from the main window.
- `terax-control-protocol::hook` holds the hook method types, the per-agent payload adapters, payload trimming and decision rendering. `src-tauri/src/modules/agent_events.rs` serves the method, and `web/src/features/agents/decisionReadiness.ts` announces whether the main window can handle decisions.
- `scripts/build-cli.mjs` builds the target-specific helper expected by Tauri's `externalBin` bundler.

Rust handles `ping`, `capabilities`, authentication, file authorization, and workspace context directly. It forwards `identify` and `open` to the main webview and bounds the wait for `control_respond`. The Solid bridge opens the editor with the typed workspace command and queues line navigation against the returned tab ID.

## Managed worker starts

`agent_start` delegates work in the lead's project without network access.
The tool schema omits `network`. Terax still accepts `false` from older clients
and rejects `true` before allocating a task. The orchestrator checks again on
every parented start, including nested workers. The lead keeps its own access.
Read-only and approval constraints still apply.

Before sending the first turn to a Codex worker, Terax checks the effective
policy returned by `thread/start`. An unknown or wider policy fails the start.
[Claude workers](claude-worker-boundary.md) use sandbox settings supplied at
launch because Claude does not report an effective profile.

For Codex workers, both start and resume clear inherited writable roots and
exclude the general temporary folders. Reconnect reapplies the last verified
access and checks the reply before dispatching queued work. If access cannot
be verified, the native job is left alone. Its row in Agents offers a retry
before opening the terminal. Unsent messages remain queued. A request to
extend worker permissions for a whole turn requires review in the native
terminal. Ordinary command decisions still go to the person.

## Transport and authentication

The app binds an ephemeral loopback TCP port and writes a discovery descriptor to the user cache directory under `terax/control.json`. The descriptor contains the protocol version, address, process id, app version, and a random 256-bit token.

Security properties:

- The listener binds only to `127.0.0.1`.
- The Unix control directory is mode `0700`; the descriptor is atomically replaced with mode `0600`. Windows uses the current user's inherited profile ACL.
- Every request carries the token and is rejected using a constant-time comparison when it does not match.
- Messages are newline-delimited JSON and capped at 64 KiB.
- Request ids are bounded and restricted to log-safe ASCII.
- Connections and pending UI requests are capped at 32, with bounded read, write, and UI response timeouts.
- The CLI verifies that a cache descriptor still names a live Terax process before sending its token.
- A hook names its pane in the caller context. The pane must belong to a live PTY, hook payloads are trimmed by the CLI (at most 40 KiB, 1 MiB read from stdin) and re-bounded by the adapters, and tool and subagent events are rate limited per pane.
- A hook that waits for a permission decision is answered twice: an interim result with `held: true` right away, then the decision. The CLI waits about two seconds for the first answer and extends the wait only after `held`, so a dead or foreign endpoint never costs the decision wait.
- A held hook keeps its connection for at most 15 minutes, no more than four per pane and sixteen overall. It is released immediately when the pane's window has not announced decision support, and cancelled when the agent disconnects, the pane closes, or that window withdraws or reloads its page (support is tracked per window and cleared on page load). Request ids are random and only the requesting connection learns them.
- File paths are canonicalized and required to reference a regular file inside an authorized workspace before the editor is opened.
- The descriptor is removed only when it still belongs to the exiting process, so an older instance cannot delete a newer instance's endpoint.

The token is injected into Terax-spawned native shells together with `TERAX_PANE_ID`. Child coding agents inherit the caller context intentionally, which gives them the same local UI-control capability as the terminal that launched them. Tokens must never be logged or added to command output.

## Command discovery inside a PTY

The packaged helper is named `terax-cli` because a macOS app bundle places sidecars beside the GUI executable, which is already named `terax`. At app startup Terax creates a user-private, per-process `bin/terax` hard link to the packaged helper, falling back to a symlink on Unix or a copy on Windows. That directory is prepended to the PTY `PATH`.

Existing Bash, Zsh, Fish, and PowerShell integration also defines an interactive `terax` function that executes `$TERAX_CLI`. The real PATH entry is still required because non-interactive child shells do not reliably inherit shell functions.

Launcher directories for exited processes are removed at the next control-server startup. Live process ids are preserved regardless of directory age.

## Packaging and size

`tauri.conf.json` declares `binaries/terax-cli` as an external binary. Tauri selects the file with the current target-triple suffix and signs or packages it with the app. The release workflow passes its explicit Rust target to `scripts/build-cli.mjs`, which prevents an x86_64 macOS release from accidentally bundling an arm64 helper from the host.

The release profile uses one codegen unit, fat LTO, size optimization, abort-on-panic, and stripping. Always measure the actual target artifacts after changing dependencies.

## Current limits

- WSL panes do not receive the control credentials or CLI launcher yet. Windows path translation and WSL networking must be implemented and tested together.
- Terax does not yet install a global command for external Terminal.app, PowerShell, or other terminals. The bundled helper and cache descriptor already support that future installer step.
- The CLI does not launch a stopped Terax app yet.
- Split, tab, screen-read, and input commands are not part of protocol version 1 yet.
- Agent hooks are inert in WSL panes for the same reason the credentials are not injected there.

These limits are explicit so unsupported paths fail as unavailable instead of silently targeting the wrong pane or exposing a credential for a command that cannot connect.

## Extending the protocol

1. Add the method constant and typed parameters to `terax-control-protocol`.
2. Validate authentication, protocol version, bounds, and OS-facing inputs in Rust.
3. Handle the method in Rust when it does not require view state. Route only UI-bound work to the frontend.
4. Resolve the explicit caller pane before falling back to active UI state.
5. Return structured errors and keep `--json` output stable.
6. Add protocol, parser, routing, platform, and size checks.

## See also

- [`TERAX.md`](../../TERAX.md) - architecture source of truth
- [Two-process model](two-process-model.md) - Tauri IPC boundary
- [PTY shell integration](pty-shell-integration.md) - environment injection and shell startup
- [Security model](security-model.md) - workspace and secret boundaries
