# Assistant runtime

The native host starts and cancels provider turns under the owning window and document. Credentials resolve in Rust. The Solid chat feature reads conversation history and subscribes to incremental turn events through the state stream.

- `src-tauri/crates/terax-ai/src/wire/` builds provider requests and decodes streaming responses.
- `runtime/` runs the bounded tool loop, handles cancellation, approvals and checkpoints, and publishes turn events.
- `tools/` defines tool schemas, path policy and redaction. `src-tauri/src/modules/ai/tool_host.rs` executes authorized operations against native workspace and terminal resources.
- `history/` reads versioned conversations and migrates legacy UI-message arrays. The host owns session files and atomic writes.
- `web/src/features/chat/` renders messages and reviews, captures attachments and submits typed commands. Editor and source-control views use the same native assistant for completions and commit messages.
