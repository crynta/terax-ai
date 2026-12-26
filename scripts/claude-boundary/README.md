# Read-only temp policy

Per the owner's revised definition, Claude's own `/tmp/claude-<uid>` may change;
the project, home and other folders may not. The root deny has been replaced with
explicit denies of the project's default grant, all home convenience grants and
the legacy shared Claude temp grant. The native sandbox denies other writes by
default. Both the launcher environment and settings pin the per-user temp path.
No whole `/tmp` grant is added, and network restrictions are unchanged.

Run `containment.py --run-haiku` outside the sandbox (owner only, uses credits).
It exports the actual Rust settings and requires native tool-result evidence:
cat tracked and a file in Claude TMPDIR succeed; project, sibling, home, unrelated
/tmp writes and network fail. Missing or repeated calls fail, as do missing tool
results. It also checks denied files independently. Read-only Edit/Write remain
disabled. The new temp behavior is not yet a claimed native pass.

No-model checks:
`PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts/claude-boundary -p 'test_results.py'`.

# Current worker implementation

See [Claude worker boundary](../../docs/architecture/claude-worker-boundary.md).
`containment.py --run-haiku` is the owner-run paid native test using exported Rust
settings. The earlier probe below remains a regression witness for Claude's own
initialization behavior; Terax now checks prerequisites and visible launch errors.

## Historical startup probe (brief 176)

Production launch settings are unchanged. This probe records a startup failure
that the proposed settings alone do not turn into a fail-closed worker launch.
Do not treat this fixture's JSON as a validated production security policy.

Run `python3 scripts/claude-boundary/probe.py --claude /absolute/path/to/claude`
inside an environment that denies Unix socket binding. It uses its own temporary
home, config, project and temp directory, no inherited credentials, `--bare`, a
fake API key and a localhost port-9 endpoint. It never runs `doctor`, opens a
listener, starts a background daemon, or requests tool execution. The child has
an eight-second timeout and is killed/reaped by its parent. Fixtures are retained
at the printed path for inspection. No actual provider or paid model is used.

Exit 1 records an API attempt *after* a logged sandbox initialization failure;
exit 2 is inconclusive, including on a machine where initialization succeeds.
Neither exit proves tool execution escaped a sandbox. The test is deliberately a
startup-order regression probe, not a passing containment test.

## Observed on Claude Code 2.1.352

The isolated interactive `/status` showed command-line settings as its source,
no auth token and the fake-key localhost endpoint. `/sandbox` refused changes
because higher-priority settings override it; it did not report an active sandbox.
The print-mode debug log confirmed the flag settings' deny/ask rules loaded.
With `sandbox.enabled` and `sandbox.failIfUnavailable` both true, initialization
failed binding its Unix multiplexing socket with EPERM. The same process then
attempted `/v1/messages` on the fake endpoint and retried. The timeout reaped it.
Thus this version continued its session after that initialization failure. No
real API response, tool execution, or background-worker escape was demonstrated.
The isolated interactive session exited through `/exit`; no fixture daemon ran.

The first diagnostic used `doctor --bare`; unexpectedly, doctor attempted a
Keychain writability diagnostic. macOS rejected it with authorization errors.
No successful Keychain change was reported. This was contrary to the intended
no-Keychain probe, so doctor was not repeated and is excluded from this script.
Do not infer that bare mode suppresses doctor's diagnostics from its normal
session promise to skip Keychain reads.

## Scope and remaining proofs

The current [settings reference](https://code.claude.com/docs/en/settings-reference#sandboxnetworkstrictallowlist)
explicitly includes `--settings` for strictAllowlist. Its filesystem.disabled
entry lists user/managed scope; effective override behavior on 2.1.352 remains
unproven by this probe. Empty domains can also merge with other allowed domains;
a worker policy must account for all loaded scopes, including managed policy.

The [failIfUnavailable reference](https://code.claude.com/docs/en/settings-reference#sandboxfailifunavailable)
describes startup refusal for unsupported platforms or failed dependency checks.
It does not establish refusal after every runtime initialization error. The
observed Unix-socket failure is one such case. A reliable adapter needs a positive
startup/containment gate (or an independently enforced boundary), not just these
JSON keys. This is not a conclusion that such a gate is impossible.

Once that requirement is met, test actual native tools with disposable fixtures:
project write succeeds; sibling, `..`, symlink escape and disposable-home writes
fail; curl/direct host access fails; unsandboxed retry fails; and outside-project
Edit/Write/NotebookEdit fail even after approval. Repeat for read-only access.
These are still required tests, not results from this startup probe. Native active
sandbox and tool checks requiring sockets must run outside this sandbox. Do not
restore the stronger settings claim or resume 174 before those proofs exist.

The [sandbox reference](https://code.claude.com/docs/en/sandbox-reference) distinguishes
shell confinement from file-tool permissions and programs running outside it.
The fixture uses both sandbox and file-tool settings but does not prove either
execution boundary. Brief 176 explicitly requires stopping on an unenforced
condition, so no production grant or new launcher behavior is included here.
