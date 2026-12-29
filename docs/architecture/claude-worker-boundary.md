# Claude worker boundary

Restricted worker settings now enable the native sandbox, require availability,
disable unsandboxed retries and automatic Bash approval, and keep filesystem
isolation enabled. No-network profiles use a strict empty allowlist plus a
wildcard deny. File tools use blockWritesOutsideWorkingDirectories and a scoped
Edit rule; read-only profiles deny Edit/Write/NotebookEdit plus sandbox writes to the
project, home and legacy shared Claude temp directory. The native sandbox denies
other writes by default; only Claude's per-user `/tmp/claude-<uid>` remains writable
for bookkeeping and temporary files, per the owner's revised policy. Prerequisites are checked before
credentials are created: macOS uses the built-in runtime, Linux must successfully
run bwrap --version and socat -V. Native Windows has no supported worker runtime;
use WSL2. Failure returns an installation sentence instead of launching Claude.

The launcher excludes user/project/local settings sources for these sessions so
their extra directories, excluded commands or domains cannot expand the worker
policy. Explicit Terax settings/hooks/MCP remain; managed policy retains Claude's
own precedence. No personal configuration is modified. The launcher and generated settings pin
CLAUDE_CODE_TMPDIR to that per-user directory; the legacy CLAUDE_TMPDIR override
is removed from the launch environment. Paths with permission-rule
metacharacters are refused rather than expanded into a wider grant.

For linked worktrees, Git resolves --git-dir and --git-common-dir. The extra write
paths are exactly the worktree's own metadata directory, shared objects, and the
current branch's ref/reflog files and locks. Detached worktrees get no shared ref
grant. The common directory as a whole, its config/hooks and other branches are
not granted. Symlinked metadata paths are rejected. Read-only workers get none
of these exceptions. Ordinary repositories need no external Git grant.

The finite launch stdout/stderr is checked for sandbox initialization failure
lines. A successful launcher that reported such a failure is stopped using the
existing receipt/session identity and reported as a failed start. This adds no
poller. The CLI may omit daemon-side diagnostics from that output; no reliable
runtime-failure field is known in its hooks. Arbitrary assistant/tool text is not
treated as a trusted runtime failure notification. These limits remain; platform
prerequisites do not prove every later kernel operation will succeed. This is the
owner's chosen startup check, not a claim that Claude failIfUnavailable covers
all runtime failures.

The owner's 2.1.352 macOS run proved --settings containment for approved project,
sibling, home, symlink, network and outside Write cases. The new Git exceptions,
revised read-only temp exception still requires the native test below; Linux runtime
also remains pending. Unit tests cover settings and exact metadata grants.

From this worktree, load the repository environment. Cargo inherits the caller's
target and toolchain settings. Set HOME, CLAUDE_CONFIG_DIR and TMPDIR to separate,
isolated absolute directories under the checkout. Prepare the isolated login
before opting in to the paid run.

```sh
python3 scripts/claude-boundary/containment.py --run-haiku
```

This OWNER-ONLY script uses Haiku/account credits and creates a disposable Git
repository and linked worktree. It exports real Rust-generated settings through
an ignored test, disables hooks, MCP, user settings and session persistence, and
pre-approves tools. It checks files and the commit independently. Each expected
Bash command in both modes needs one matching native result, including network
denials. A unique temp write must print its physical marker path under
`/tmp/claude-<uid>` (also `/private/tmp/claude-<uid>` on macOS) before cleanup.
Missing, repeated or inconclusive evidence fails verification. Inspect both
saved streams for the explicit unsandboxed retry, Edit and Write refusals.
The script retains fixtures and outputs under the caller's TMPDIR.

The native runtime is an allow-only filesystem policy. Its extra home log/debug
write grants are removed by the home deny; its legacy `/tmp/claude` grant is
explicitly denied (both macOS spellings). Nothing grants `/tmp` or `/private/tmp`
as a whole. Project siblings remain outside the allowed write roots. Reference:
[runtime write defaults](https://github.com/anthropics/sandbox-runtime/blob/main/src/sandbox/sandbox-utils.ts).
The owner-run script now requires native evidence for successful `cat tracked`
and a Claude-temp write, and for project, sibling, home, unrelated `/tmp` and
network denials. Missing/repeated attempts fail; CLI exit 0 alone never passes.
