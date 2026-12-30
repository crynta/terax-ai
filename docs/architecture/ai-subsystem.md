# Assistant runtime

The native host starts and cancels provider turns under the owning window and document. Credentials resolve in Rust. The Solid chat feature reads conversation history and subscribes to incremental turn events through the state stream.

- `src-tauri/crates/terax-ai/src/wire/` builds provider requests and decodes streaming responses.
- `runtime/` runs the bounded tool loop, handles cancellation, approvals and checkpoints, and publishes turn events.
- `tools/` defines tool schemas, path policy and redaction. `src-tauri/src/modules/ai/tool_host.rs` executes authorized operations against native workspace and terminal resources.
- `history/` reads versioned conversations and migrates legacy UI-message arrays. The host owns session files and atomic writes.
- `web/src/features/chat/` renders messages and reviews, captures attachments and submits typed commands. Editor and source-control views use the same native assistant for completions and commit messages.

## Amazon Bedrock

**Settings > Models and keys > Add provider > Amazon Bedrock** creates
a saved endpoint for chat, commit messages and inline completion.
Set the model ID, AWS Region and an existing AWS profile name. The
model must support the Bedrock Runtime Chat Completions API in that
Region. Choose a tool-capable model for Ask Terax. Adjust the context
limit to match the model.

For a profile named `work`, use the `[work]` section in
`~/.aws/credentials` or `[profile work]` in `~/.aws/config` on the host.
The profile needs `aws_access_key_id`, `aws_secret_access_key` and, for
temporary credentials, `aws_session_token`. Refresh temporary keys in
the file when they expire. Terax reads the files for each request. The
Region in the card determines both the destination and signing scope.
SSO, role assumption, external credential processes and AWS login
profiles are unsupported.

The native transport signs the serialized request for
`https://bedrock-runtime.{region}.amazonaws.com/openai/v1/chat/completions`.
It requests usage and waits for the finish reason and `[DONE]` before
asking for tool approval. For GPT-OSS it removes leading reasoning
blocks and preserves the exact answer, including indentation in code
completions. This route does not implement Converse or Mantle.

For a Bedrock API key, add an **OpenAI Compatible** endpoint with a
base URL such as `https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1`.
That choice uses the existing key storage and never signs with a profile.
