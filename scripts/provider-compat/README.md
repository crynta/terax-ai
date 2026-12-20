# Offline Codex fixture

Run the synthetic checks from the repository root with Node 24.

```sh
node --test scripts/provider-compat/codex.test.mjs
```

The checks open no sockets and launch no provider. They exercise trace accounting
only. They establish no Windows CLI version, retry behavior or Terax terminal
signals. The separate `responseStream` is a fixed text-only SSE body adapted from
the Responses wire tests in `src-tauri/crates/terax-ai/src/wire/tests/mod.rs`.

The observer uses the Codex 0.179.0 generated app-server v2 schemas. Create one
`codexTrace(threadId)` per connection and thread. Pass decoded `turn/start` and
`turn/interrupt` requests to `sent`, and replies, notifications and command
approval requests to `received`. Call `stop()` at disconnect and use a fresh
observer after restart. A stop or interrupt request implies no terminal outcome.

`acceptedTurns` counts distinct `turn/started` IDs first seen after a linked
start request. A link needs a
matching JSON-RPC `TurnStartResponse` or a `userMessage.clientId` matching
`TurnStartParams.clientUserMessageId`. Each attempt uses a fresh RPC ID.
A message can also steer a running turn. `linkedEarlierTurns` counts starts
seen before their first linked request and keeps them out of the acceptance count.
Unlinked starts, repeated starts, missing replies and incomplete turns stay
separate. A missing reply alone cannot explain why it was absent. Only
`turn/completed` supplies an outcome.

The observer checks the metadata it uses and skips unrelated methods. Discard
the trace on error. Limits are 128 frames, 128 items per turn notification and
128 code units per identifier. Only counts, fixed event names and ordered
statuses leave the observer. Keep raw traffic out of logs and files.

Any future live run needs a disposable user or VM and a synthetic project.
First verify isolation of credential stores, personal CLI homes, startup
scripts and hooks, with egress restricted to the scripted loopback model.
