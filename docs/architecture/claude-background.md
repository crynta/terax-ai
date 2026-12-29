# Claude background sessions

Claude Code 2.1.352 moves a foreground conversation into its own daemon when the person chooses Background. The Terax pane then contains a view (`claude attach` or agent view), not the process executing hooks and MCP calls. A daemon's inherited Terax pane id, credential and address identify its original launcher; they cannot authorize its later sessions.

## Current boundary

On macOS and Linux a verified background process may request [consent for its own session and project](background-consent-preflight.md). The person must approve the request in Terax. Display discovery and attachment grant no tool, filesystem, network or approval rights. The existing direct-pane ancestry and private-credential checks are unchanged.

Background Claude leads retrieve queued worker results through `agent_read` or a bounded `agent_wait`. A timeout means no new matching event was observed. It does not establish worker state. After a restart the lead needs fresh verification and consent. The in-memory wait history is gone, but `agent_list` and `agent_read` identify the next retained result for that caller. Omit `turn` for the latest result or pass a queued turn number for its retained preview. Only a matching receipt consumes that result. Earlier turns have no full transcript in the journal.

An agent wait returns one event and its cursor. Pass that cursor as `after` to continue. This keeps a burst of results inside the control frame limit. A result-bearing read or wait asks for a receipt on its original connection. The bridge sends one ASCII `1` after flushing the MCP response to stdout. The host checks caller liveness and any background consent, commits the matching turn and returns `1`. The two-second acknowledgement exchange runs outside the engine lock. There is no separate receipt endpoint.

While a lead reads or waits for its worker, Terax holds automatic delivery of the affected batch in memory. An outstanding receipt never changes a batch already sent to a connector. Every transport exit releases the hold. A failed write leaves queued results available for retry or normal delivery within the existing retention limits.

The receipt confirms output to the MCP pipe. Whether a model acted on it remains unknown. An old bridge cannot confirm delivery. A crash between output and commit can repeat a preview. The receipt is bound to the returned agent and turn so it cannot consume a newer turn.

The disposable 2.1.352 experiment found a PID/start-time/session/job registry and job rendezvous sockets, but no authoritative association from the attached client PID to the currently displayed job or its live permission mode. Attach clients use a shared daemon control socket. Agent-view navigation changes the displayed job; the process title becomes `claude agents`. `unwatched` distinguishes no viewers from some viewers, not one specific viewer from multiple viewers. A process command line, title, socket adjacency or inherited environment is insufficient for the complete authorization chain.

A future provider-supported join needs the executing worker PID and creation time, current session/job id, current attached client PID and creation time, attach generation, and current permission mode. Terax must independently verify that client is foreground in exactly one eligible live pane. Recheck at every call and invalidate on detach, navigation, process exit, daemon restart and Terax restart. No shared-daemon credential can substitute for this proof.

| Situation | Current behavior and required future behavior |
| --- | --- |
| No attached pane | Require live process verification and explicit background consent. Keep results queued for the lead. |
| One or two attach clients | Attachment alone cannot authorize calls. The executing process still needs its own proof and consent. |
| Detach and reattach | No authority survives by inherited environment. Resume the same foreground native session to recover its existing lead and queued results. |
| Daemon restart | Old PID/start-time proof is invalid. The same job id alone grants no authority. |
| Terax restart | Old pane credentials and consent expire. A verified foreground rebind or fresh background consent for the same identity can recover retained results. |
| Foreground-to-background new session id | Discovery merges only explicit `movedFromSessionId` lineage. It does not reparent managed workers or authorize a new lead. That coordination handover remains unsupported. |

The honest fallback is to finish the turn, stop that specific background job, then resume the same conversation in a Terax tab. Resume alone reconnects to a live background process and does not reload tools. When leaving a foreground session for setup changes, choose **exit**, not **background**. Setup lists older live background workers using matching PID/start-time and job records, alongside open panes. Commands are instructions for the person, never automatically executed.

## Hooks after a restart

Claude's service keeps the environment a session was started with, so `TERAX_CLI`, the address and the credential are those of a Terax that may be gone. `TERAX_CLI` is therefore the installed copy in `Terax/bridges/{identifier}`, which every start of the same build refreshes. When the old address does not answer, or no longer knows the pane, a Claude hook goes to the running Terax found in the private descriptors beside that copy. It names no pane. Terax verifies the peer, the background worker and its session as above, then looks for the one local pane whose foreground program is `claude attach` for exactly this job. That pane shows the state, the questions and the context of the session, and the person can answer there. It never makes the session a lead and grants no tool rights. With no such pane, two of them, or a client that has moved on, only the account's limits are taken.

Sessions started by a Terax older than this still hold a path that is gone. They need one stop and resume.

## Display lineage and retained results

A job's `state.json` records `sessionId`, `resumeSessionId` and `movedFromSessionId`. Discovery follows only validated UUID edges whose directory matches the job prefix, rejects competing successors and cycles, and never hides a live predecessor. It requires a destination row and retains the original start time. Matching names are not evidence. These files are an unstable Claude implementation detail: unknown or malformed shapes leave rows separate.

A detached typed lead already retains results in its durable acknowledgement queue; ending it now preserves the visible queue count. The Agents row says “results waiting for lead” while ended or stale. Existing retention bounds remain 32 turns and seven days; no claim of indefinite delivery is made. A conversation that changes native id is not silently rebound to the old lead. Its results remain available on the original lead and workers.

## Join with feat/for-you (1b499274): design only

Do not duplicate recognition inside `agent_flag`'s `meta.cli` branch. Once provider attachment proof exists, put the entire worker/job/client/live-pane verification in one shared resolver and use its result for flags, hooks and tools. Keep existing direct-pane verification as its other explicit case. No background bypass has been added here.

For `close_pane`, the distinguishing fact must be **whether the process owning the approval request is the verified foreground session process or a separately verified daemon worker**. A background worker's PID plus creation time and job/session identity can survive the attach client's exit. Closing only that verified view must detach the surface and keep the prompt pending; it must not answer, cancel, or declare the requester dead. An ended/reused worker PID, lost request channel, or authoritative provider cancellation is different. Inherited `TERAX_*`, a session title, or the absence of an attach client does not establish worker death. Without proof, do not claim a pending background approval has been resolved.

Public behavior references: [agent view](https://code.claude.com/docs/en/agent-view), [sessions](https://code.claude.com/docs/en/sessions). The isolated experiment used its own HOME and CLAUDE_CONFIG_DIR, no owner credentials, and selected Haiku; authenticated model/tool execution was unavailable.
