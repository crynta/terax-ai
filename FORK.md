# FORK.md

Personal fork of crynta/terax-ai. TERAX.md is the architecture doc and quality bar; this file adds fork rules. The original task cards are in `fork-plan/PLAN.md`; read [the plan index](fork-plan/README.md) for their historical scope. Current fork guides and validation reports are indexed in [docs/fork/README.md](docs/fork/README.md), and maintained commands in [scripts/README.md](scripts/README.md).

## Environment

- Run `source scripts/fork/agent-env.sh` before any node, pnpm or cargo command. The user's shell defines lazy nvm functions that recurse in tool shells, and the default node is too old.
- `ls` is aliased to eza with icon glyphs; use `/bin/ls`, `find` or `rg`.
- Dev app: `pnpm fork:dev`. Port 1420 is strict: one dev app at a time.
- Release build: `pnpm fork:release` (add `--install` to copy into /Applications). The DMG lands in `release/Terax-Fork-<version>-<arch>.dmg` (gitignored).
- The fork is a separate app: `Terax Fork.app`, identifier `dev.terax.fork`, its own icon, no file associations, no updater. It installs next to the stock `Terax.app` and keeps its own settings, sessions, orchestra data, control socket and shell-integration cache (`~/.cache/terax-dev.terax.fork`). Shared with the stock app: the `terax-ai` keychain service (API keys) and `~/.config/fish/conf.d/terax.fish`.
- Stop an orphaned dev binary by path only: `pkill -f target/debug/terax`. Never `pkill -x terax`: it kills the user's installed Terax.

## Gates and baseline

- FE: `pnpm lint && pnpm check-types && pnpm test` (baseline after the 2026-11-09 upstream sync: 0 lint errors, 109 warnings max, 4991 tests).
- RS: `cd src-tauri && cargo clippy --all-targets --locked -- -D warnings && cargo test --locked` (baseline 1425 passed across all test binaries).
- SIZE: `pnpm build && pnpm size` when frontend code is added. Total client JS is capped at 1600 kB gzip (raised from 1598 on 2026-12-18 for the phone UI audit fixes: Retry now without unpairing, the panel's settings icon and failed-state detail; raised from 1592 on 2026-12-18 for the phone features taken from the Friderluvsu fork: SSH relay and Telegram settings in the phone panel (lazy), its status dot and tunnel progress, and reporting the phone preferences to native at launch; raised from 1586 on 2026-12-18 for the merge of the Friderluvsu fork: Settings as a tab, terminal titles from OSC 0/2 and upstream's selection and clipboard fixes; raised from 1515 at the 2026-11-09 upstream sync, which brought upstream's git review, quick open, structured agent hooks and renderer v2 on top of the fork features, and from 1545 on 2026-11-19 for the phone's live updates, permission answers and real terminal colours, and from 1552 on 2026-11-30 for the sidebar agents list and wiring the agent state model it reads, and from 1560 on 2026-11-30 for pane headers, pane zoom and the Graphite theme, and from 1564 on 2026-11-30 for Herdr-style framed panes with header actions and drag-to-move, and from 1566 on 2026-11-30 for agent peek, pins, unread marks, next/previous agent and sub-agent rows, and from 1570 on 2026-11-30 for the sub-agent rail, about 5 kB of it a lazy chunk loaded when a rail first opens, and from 1580 on 2026-12-04 for Herdr's pane gaps and its Ink, Moss and Atom One Dark themes, and from 1582 on 2026-12-10 for the phone and agent-list bug fixes: single-flight phone sends and answers, held chat replies, peek-aware shortcuts, sub-agent expiry and pane drag cleanup); measure current headroom instead of relying on older estimates. The Ghostty primary terminal chunk is capped at 75.5 kB (raised from 74.5 on 2026-12-18: the OSC 0/2 title tracker and upstream's selection fixes (#1515, #1520, #1523, #1525) run in the session; raised from 74 on 2026-12-11: it was already 457 B over after the earlier fork work, and the phone's one-write paste added a bracketed-paste accessor). New UI goes behind `lazy()`; this reduces startup loading but all lazy chunks still count toward the total.
- Format only the files you touched (`pnpm exec biome format --write <files>`, `rustfmt <files>`). The repo does not pass a repo-wide format check; never reformat everything.

## Parallel work

- Each task lives on branch `task/<ID>` cut from `fork/main`; parallel tasks use separate git worktrees (`pnpm install --frozen-lockfile --offline` first).
- One shared `src-tauri/target` holds a cargo lock. A Rust task in a worktree sets `CARGO_TARGET_DIR=$HOME/Library/Caches/terax-fork/target-A` or `target-B` as assigned; the main checkout target belongs to the integrator.

## Fork conventions

- Do not add AI co-author trailers or generated-by signatures to commits or documentation.

- Fork code goes into new modules (`src-tauri/src/modules/remote/*`, `src/modules/remote/*`, `src/modules/html-preview/*`, ...); edits to hot upstream files (App.tsx, useTabs.ts, settings/store.ts, lib.rs, useGhosttyTerminalSession.ts) stay minimal.
- Fork preferences live in `src/modules/settings/store.ts` and are shown in the Fork settings section.
- Upstream sync: `git fetch upstream && git merge upstream/main` into `fork/main`, then run all gates. Last synced to upstream main on 2026-11-09 (commit "fix(ai): authorize native file reads and searches (#1446)").
