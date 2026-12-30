# Codex compatibility fixture

Run the synthetic checks from the repository root with Node 22 or later.

```sh
node --test scripts/provider-compat/*.test.mjs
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
route that passes validation consumes one step. `complete` serves synthetic
text, `fail` returns a client error and `hold` waits for cancellation or five
seconds of inactivity. The server closes open connections on teardown. HTTP
counts are separate from accepted turns. The text frames follow the examples
in `src-tauri/crates/terax-ai/src/wire/tests/mod.rs`.

A temporary home cannot isolate Windows credential stores, startup scripts,
hooks or outbound connections. Live runs require a disposable OS user or VM
with those boundaries verified first. Keep raw traffic out of logs and files.
The fixture alone establishes no real CLI behavior or terminal signals.

## Opt-in delivery exercise

```sh
node scripts/provider-compat/scenario.mjs --synthetic
```

This runs one in-process fake transport against the same temporary loopback
fixture. The driver accepts only `--synthetic`. It never launches a CLI, runs
a command, reads a profile or writes terminal input. The output identifies
the fake transport version and leaves `providerVersion` null.

After a warm-up request, a `challenge` step creates a fresh worker value.
The fake lead gets the value in its delivery frame. The `receipt` step only
returns the current server-generated value after an exact matching POST.
The server compares chunks without retaining or reflecting request bodies.
An intentional retry reuses that value and client message ID across two
starts. The idle case sends two copies in one request. The busy case links
to a turn already in progress.

With `codexTrace(threadId, challenge)`, the additional `delivery` fields count
requests containing the value, extra copies within each request, command
item starts, exact final-message acknowledgments, replayed items and explicit
declines. The trace allows up to 128 input parts of at most 4096 code units
per text part. A user-message echo needs both the matching ID and the value
to link delivery evidence. Only live item notifications after the linked
send count. A late reply can establish that link without changing event
order. A command item start alone cannot establish that a process ran.

The held HTTP stream is canceled locally. Interruption and refusal come
from separate synthetic frames. `streamReset` destroys an in-memory stream
after the message echo and before the start reply. `freshStream` delivers
the late reply and replay to a new observer. `freshTrace` exercises a new
delivery with reused IDs. These cover connection-local accounting only.
This in-process exercise cannot verify provider crashes, process restart,
transport recovery or Terax orchestration.

Live evidence still needs an isolated host, a verified provider version and
a source-bound transport. Reverse delivery also needs a human-operated
interactive terminal with an unsent draft and then an erased line. Observe
submission and approval separately. Neither draft state proves either action.

## Opt-in Node stdio exercise

```sh
node scripts/provider-compat/stdio.mjs --synthetic-stdio
```

This tests a subset of the [app-server protocol](https://developers.openai.com/codex/app-server/)
and [0.179.0 wire types](https://github.com/openai/codex/tree/rust-v0.179.0/codex-rs/app-server-protocol/schema/typescript).
Only the fixed Node peer runs. The driver accepts no executable, URL or
profile. Each peer gets the temporary fixture environment, a five-second
deadline and a limit of 128 JSON lines and 64 KiB in each direction.

The parent obtains a challenge over loopback. After initialization and
thread setup, the peer receives the value through `turn/start` and posts
one copy for a receipt. Idle duplicates the input. Busy adds input after
a warm-up start. Retry omits the first RPC reply and repeats the client
message ID. Cancellation interrupts a held POST. The only approval
exchange is a scripted decline, with no executable command.
Command items are synthetic start notices. Only the Node peer runs.

In `lost` the peer exits after receiving the HTTP response, before sending
the start reply, final message or completion. After process close a new
peer handles `thread/resume`. A fresh trace sees a delayed reply and
scripted stale events for the same value during a new send with fresh
RPC and client IDs. Only the new turn should earn a receipt. The HTTP
group `lostAndReconnect` covers both processes and one shared challenge.

The integration boundary is the initialized JSONL exchange in `connection`.
The peer supplies abbreviated setup replies and scripted events. There is
no provider state recovery. A live test would need a version-bound launcher
and a scripted Responses route as described below. Require
explicit operator opt-in, a disposable VM with verified outbound denial,
isolated home, state and credential store, and no automatic login or
inherited process settings. Keep reverse delivery manual as described above.

## Responses HTTP subset

Use a script of only `stream` and `stall` steps. Call the fixture callback's
`responseTrace(threadId)` once. Send the frame from `start(rpcId, clientId)`
for each step in sequence. Each start gets a fresh marker, including retries
with a repeated client ID. Pass replies and notifications to `received` and
call `stop()` after EOF. The verifier uses `codexTrace` for lifecycle counts.

The fixture checks selected fields of the [0.179 request](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/core/src/client.rs#L1393-L1462)
with model `terax-fixture`, a reasoning object and `reasoning.encrypted_content`
in `include`. It accepts a single copy of the active marker as the final user
message. It parses up to 128 KiB of uncompressed JSON in memory, rejects
authorization and cookie headers, and never prints or persists request bodies.

`stream` sends creation, assistant item, delta, final item and completion
events following the [Codex SSE tests](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/codex-api/src/sse/responses.rs#L798-L819).
Only a valid POST generates a fresh answer. A receipt requires that answer in
a live final message on the matching turn after the server finishes writing
the final SSE events. Write completion alone cannot prove the peer read them.
Each item ID keeps its turn and type across events and snapshots. A start
after that item's completion fails the trace. Snapshots never earn receipts.
This script expects an error-free `inProgress` start reply, even if delivered
late, and one error-free `turn/completed` with status `completed` for a stream.
`stall` stops after creation so the client can send `interrupt(rpcId)` and
close the stream with status `interrupted` and no receipt. Wait for both the
interrupt reply and the completed turn before starting another step.
The tests script the [app-server notifications](https://developers.openai.com/codex/app-server/)
separately. The replay and explicit retry are test inputs. Neither an HTTP
disconnect nor a repeated client ID establishes a provider outcome.
