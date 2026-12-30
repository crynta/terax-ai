# Agent alerts and coordination setup

Claude and Codex have one reviewed installation (`agent/setup.rs`) and one status returned to settings and the bell menu. The old hook-only mutation commands refuse these two providers; launching a group never changes their configuration. The main window offers this setup once on its own page of the welcome, before the closing one (`features/welcome`, setting `welcome`): on the first start (`new`), and on the first start with settings of a version without it (`updated`). It writes only on the press and applies exactly the revisions shown at that moment. Escape, Later, another tab or the palette count as an answer. "Set up agents" in the palette and in Settings brings this page back alone (`agents`), and "What's new" in Settings the whole welcome. Gemini and Pi retain their independent alert adapters. Windows uses the same reviewed receipt for alerts and explicitly reports that coordination is unavailable there.

## Historical ownership

Ownership is an equality check of the complete event group, not a match for the word Terax. Mixed groups, extra keys, custom matchers, changed commands and appended shell code stay untouched. Each form is matched only under its original provider/event. JSON edits retain foreign source bytes.

| Git source | Exact generated forms recognised |
| --- | --- |
| `b021c071` | Claude UserPromptSubmit/Notification/Stop: `[ -n "$TERAX_TERMINAL" ] && printf '{"terminalSequence":"\\u001b]777;notify;Terax;STATE\\u0007"}' || true`, STATE respectively working/attention/finished; group contains only `hooks`, one command with `type` and `command`. |
| `b021c071` migration fixture | Notification: `[ -n "$TERAX_TERMINAL" ] && printf '\033]777;terax;notify\033\\' > /dev/tty || true`. |
| `89e399a4` | Codex/Gemini POSIX: `[ -n "$TERAX_TERMINAL" ] && printf '\033]777;notify;Terax;AGENT;STATE\007' > /dev/tty; printf '{}'`. Codex has no matcher; Gemini has matcher `*`. |
| `89e399a4` Windows generator | Codex/Gemini: `"PATH/terax.exe" __terax_notify AGENT STATE`. Only the quoted path varies; no quote/newline or additional command is accepted. Claude did not ship this helper form. |
| `1b877c39` | Current `TERAX_CLI` hook command in POSIX, cmd or PowerShell form (see `hook_command`). Full groups include only that generator’s shell, name, timeout and async fields. |
| `73fda1ae`, `0013d58f`, `1bfe961c` | Earlier synchronous tool groups; formerly installed optional lifecycle/tool groups; PermissionRequest timeout 660 before 960. Removed events are removed only if exactly recognised. |

The legacy test containing a Claude Windows helper was not evidence that the generator shipped it; it now remains foreign. An unknown historical form must be added with an exact historical generator/fixture and regression, never a broader substring rule.

## Review, updates and removal

Review shows only changed Terax fragments and the count of replaced older hooks, never unrelated credentials. Apply rebuilds the plan, verifies the reviewed revision, locks the private setup transaction and Claude's logical config path, and rechecks file identity/content before each atomic write. Repeated updates retain the first private backup. Remove restores the exact original file when unchanged; after unrelated edits it restores only original owned entries and preserves those edits. Backups stay outside repositories with private Unix modes.

An empty file counts as a missing one and is restored empty. A config moved into a dotfiles folder and linked back stays the same config; when the old file still exists elsewhere the setup stops and names both. A link to nothing, a folder in place of a file, `mcp_servers` written on one line, and hooks that are turned off (`disableAllHooks`, `features.hooks = false`) are conflicts that name the file, never "ready".

Codex's receipt now covers both config.toml and hooks.json. An older one-file receipt adds the second file during a reviewed update. Existing matching entries are adopted without deleting them on Remove. The released app, a preview and a development build each write the path of their own helper, `Terax/bridges/{identifier}/terax`. An entry with exactly that form and arguments is Terax's own: Set up points it to the Terax that is used now and keeps what was added to it, such as tool approvals, and removing the setup of one Terax leaves the entry of another alone and gives an entry it took over back to the Terax that had it, if that one is still set up. Any other entry called terax is a conflict that says how to remove it, never proof of ownership.

## Status and sessions

Version checks are bounded noninteractive `--version` processes in a disposable HOME/config root; no credentials or provider requests are needed. Minimum supported connectors remain Claude 2.1.351 and Codex 0.178.0. Unknown versions are unavailable, not “not installed”. An agent is looked for in the login environment and then in the `PATH` of an interactive login shell, because installers write to `.zshrc` or `.bashrc`; only `PATH` is taken from there. On Windows the `PATH` is read again from the registry, so an agent installed later is found without a restart. Authentication remains unknown unless an authoritative no-prompt observation is supplied; missing files and probe failures never imply signed out. The state contract supports that explicit observation without starting login or probing a keychain that might prompt.

The receipt records application time. Open Terax agent panes whose agent start predates it need to exit and resume. Their known UUID gives `claude --resume UUID` or `codex resume UUID`; an unresolved identity gets an explicitly labelled picker command. No title match invents an id. Commands are shown, never executed. Claude instructions explicitly say to choose exit, not background. Live background workers whose PID/start-time and job records agree are also listed, with `claude stop JOB && claude --resume UUID`: resume alone only reconnects to their existing process. Other external foreground apps remain outside this inventory. See [background-session boundaries](claude-background.md).

## Build-folder changes

Since `abb627cf`, MCP config points to `data_local_dir/Terax/bridges/{identifier[-dev]}/terax`, not the app bundle. Startup refreshes that installed copy atomically; the config path is unchanged. Hooks use TERAX_CLI. On macOS and Linux it is that same installed copy, placed at every start, so a session that outlives its Terax [still finds the next one](claude-background.md#hooks-after-a-restart). Elsewhere, or when the copy could not be placed, it is the current PTY's private per-process CLI launcher. The launcher is a hard link or copy, not a link back into the bundle, on macOS, Linux and Windows. Moving/replacing the app cannot change already reviewed config entries. Existing processes retain their launcher until that instance exits. Symlinked bridge locations are refused. Tests replace a synthetic old-build CLI with a new-build CLI and delete the old file; both stable MCP and per-instance hook launchers still resolve.
