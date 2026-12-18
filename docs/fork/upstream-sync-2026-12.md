# Upstream sync, December 2026

Source: `upstream/main` (crynta/terax-ai) at `7b41a52d`, 118 non-merge commits after the previous merge base `3301de20`. Each commit was cherry-picked onto `fork/main`; conflicting ones were ported by hand only when the fix applies to the fork's code without upstream's new subsystems.

Result: 29 commits taken (13 clean, 16 ported by hand), plus two local follow-ups (missing test imports for the Luau pick; a ble.sh PRECMD hook in `bashrc.bash` that the upstream ble.sh test expects). 89 commits are not taken; they are listed below by reason.

## Taken

Clean: drop unused grep-matcher; release Wayland bundles; nix 0.9.0 sources; wasmparser bumps (two); taiki-e action bump; Luau highlighting (#1399); no duplicate startup credential batches (#1456); Gemini 3.5 Flash-Lite and Gemini 4 Hydrogen (#1482); new and removed AI models (#1499); ble.sh cwd test (#1519); window corners behind modal overlays (#1496); keyboard-accessible shortcut recording (#1497).

Ported: cursor shapes (#1396), macOS Option arrows tagged as IME (#1400), LSP capacity (#1444), tab-strip wheel units (#1466), prompt presentation deadline test (#1521), selection autoscroll (#1515), stop selection on release (#1523), slight movement during click (#1525), double/triple click (#1520), secrets saved before success (#1447), git inspection helpers off (#1443), batched tab mutations and disposal (#1409), worktree grant provenance test (#1451), serialized clipboard copies (#1484), DNS redirects on pinned hosts (#1452, applied in `net.rs`), closing the last Git graph (#1420).

## Not taken

### Renderer v2 and resource-efficiency branch (needs a migration, not a sync)
The `perf/resource-efficiency` branch replaces the terminal stack the fork is built on: Ghostty core `ad97d33`, native GPU cell stream, multiplexed PTY transport with an off-main-thread backend, one WASM instance per terminal, one WebGPU canvas per window, procedural box drawing, startup and idle cost removal, swapchain leak fixes, resize and drag smoothing, and their docs, budgets and benchmarks (`f99105d4` through `478ac271`, about 30 commits).

Fixes built on it: fonts and Nerd Font glyph placement (#1422), lazy rare glyphs and diagnostics (#1429), shell integration and query replies (#1417, ships new WASM), keyboard, IME, paste and wheel input (#1419), WebGPU pixel-exact canvas (#1438), Windows renderer default and its revert (#1432, #1435), shared parse budget (#1441), WebGL viewport fitted to grid (#1514; the fork's canvas already equals the grid), link drags (#1522), Ctrl+V key forwarding fixes (#1475, #1478, #1506; the fork has no `pasteKeys`).

The fork's own terminal work (block prompts, click-to-place cursor, fonts index, phone access screen reads) sits on the pre-v2 model, so adopting v2 means re-porting those features onto it. Plan it as its own task.

### Overlapping with fork features
- Structured agent hooks over the control socket (#1418), control credential binding (#1455): the fork has its own agent hooks and notification flow.
- Git review, worktree and checkpoint backend (#1416), worktree tasks and `project.toml` (#1433), source-control refresh watcher (#1437): overlap the fork's orchestra task worktrees and board.
- Quick open by file name with live markdown preview (#1421) and its follow-ups (#1426, #1430, #1460): the fork's palette and markdown preview are different implementations.
- Markdown links and local images (#1502), preview media grants (#1450), markdown watch order (#1461): depend on upstream's asset-grant model; the fork has its own HTML preview.
- Paste files from the OS clipboard (#1337) and its search invalidation, explorer drive roots (#1464).

### Needs upstream helpers the fork lacks
Shell quoting series (escape/unescape for shell, copied paths, block path completion, dropped paths: #1445 and six unnumbered commits), file-index isolation (#1449), watcher planning (#1453, #1457, `fd21291a`), AI native reads and project memory confinement (#1446, #1442), Windows drop coordinates (#1477), media previews when backgrounded (#1361), JS/TS highlighting restore (`bf7e03df`, already fine in the fork).

### Dependency, CI and release housekeeping
Cargo and npm group bumps, zod security bump (#1431), notification plugin version match (#1528), window-vibrancy 0.8.1 (#1405), Linux ARM64 packages (#1439), CI action bumps, CodeRabbit config, 0.9.0 installer prep, README. Lockfile bumps conflict only because the fork's lockfiles moved; redo them with `pnpm update` / `cargo update` when needed. The zod bump is a security fix: check `pnpm why zod` and update in the fork directly.
