# Codex compatibility fixture

Run the synthetic checks from the repository root with Node 24.

```sh
node --test scripts/provider-compat/codex.test.mjs
```

The tests use invented app-server events and HTTP on loopback. They do not
launch a provider, accept a permission prompt or contact an external service.

## Counting turns

The observer uses the Codex 0.179.0 generated app-server v2 schemas. Create one
`codexTrace(threadId)` per connection and thread. Pass decoded `turn/start` and
`turn/interrupt` requests to `sent`, and replies, notifications and command
approval requests to `received`. Call `stop()` at disconnect. Start a fresh trace
after restart.

`acceptedTurns` counts distinct `turn/started` IDs first seen after a linked
request. A link needs a matching `TurnStartResponse` or a `userMessage.clientId`
matching `TurnStartParams.clientUserMessageId`. Each attempt uses a fresh RPC ID.
A message can also steer a running turn. `linkedEarlierTurns` keeps those earlier
starts out of the acceptance count. Repeated IDs link to the latest send
unless the turn already had an earlier link. Only `turn/completed` supplies
an outcome. `acceptedOutcomes` filters that completion order to accepted turns.

Unlinked starts, repeated starts, missing replies and incomplete turns stay
separate. A missing reply alone cannot explain why it was absent. Discard the
trace on error. Limits are 128 frames, 128 items per turn notification and
128 code units per identifier. Only counts, fixed event names and ordered
statuses leave the observer.

## Scripted model

`withCodexFixture(steps, run)` supplies a temporary project, a separate home
and a loopback Responses base URL to the callback. Each POST to the Responses
route consumes one step. `complete` serves synthetic text, `fail` returns a
client error and `hold` waits for cancellation or five seconds of inactivity. The server
discards request bodies and closes open connections on teardown. These HTTP
counts are separate from accepted turns. The text frames follow the examples
in `src-tauri/crates/terax-ai/src/wire/tests/mod.rs`.

A temporary home cannot isolate Windows credential stores, startup scripts,
hooks or outbound connections. Live runs require a disposable OS user or VM
with those boundaries verified first. Keep raw traffic out of logs and files.
The fixture alone establishes no real CLI behavior or terminal signals.
