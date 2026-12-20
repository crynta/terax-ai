# App lab: resource benchmark of the real application

`scripts/app-lab` measures the **real** Terax app (Solid shell, real PTYs, real
tabs and splits, real window, the release profile users run) instead of the synthetic
renderer in `scripts/renderer-profile`. It exists because the renderer lab did not reproduce
what the user sees every day: memory that jumps on every tab switch and does not come back.
Reports are written to the output directory you pass; they are never committed.

Nothing of it ships. The Rust side is behind the cargo feature `bench`, the frontend behind
`TERAX_BENCH=1` (a Vite `define` that is the literal `false` otherwise, so the driver, its
lazy chunk and every bench-only string are removed before bundling). `web/src/app/tests/dist-budget.test.ts`
builds the normal frontend and fails if any `bench` chunk or marker string is emitted.

## Windows

Use a disposable Windows VM with a clean local account named `TeraxLab` or
Windows Sandbox. Start in `cmd.exe /d` so the account has no PowerShell
history yet. Use a fresh clone on the profile drive, with Node 24, Python
3.11+, WebView2, Git, the Windows build prerequisites and the provisioned
native VT tools. Install the locked dependencies with pnpm. Leave enough
room on the desktop for a 1200 by 800 logical pixel window. Provision the
toolchain and dependency caches before disconnecting the VM network.
Keep only loopback available from launch through exit.

```cmd
python -B scripts/app-lab/windows.py --run --scenario idle
python -B scripts/app-lab/windows.py --run --scenario agents-steady --mode native-webgpu
python -B scripts/app-lab/windows.py --run --scenario agents-steady --mode native-webgl
python -B scripts/app-lab/windows.py --run --scenario agents-steady --mode adapted
```

The first invocation builds a release binary and CLI for the checked-out
revision. Later runs use the same binary after checking its digest. Both
the runner and the host check the Windows account and known folders. Each
launch has new app data, a WebView2 folder, a control file and a generated
project. PowerShell history and shell integration belong to the disposable
account. Keep the VM dedicated to these runs, with no installed
Terax, user profiles, credentials or other workloads. Discard it afterwards.

The Windows lab build skips the startup updater check. The runner checks
the VM interfaces before launch, at each phase and after exit. It rejects
an active external adapter or an unknown state. The report keeps only the
check count. These samples cannot rule out a brief network change between
phases. Keep the VM disconnected at the hypervisor throughout the run.

The default mode requires native models and records the actual renderer.
Each phase pairs the live PTY and leaf with the core that created its
model and the installed surface. Model and surface readiness are elapsed
milliseconds from the start of that initialization attempt. A failed
native attempt stops qualification and reports its duration. The adapted
control must have started directly on WASM. The two explicit native modes
also require the named renderer. If WebGPU is unavailable at selection,
fails to initialize or fails later, the report records the stage and the
time when WebGL was ready. The comparison rechecks every saved pane,
including hidden panes, against the requested mode and PTY IDs.

| Scenario | Workload |
|---|---|
| `idle` | One shell for 30 seconds, then 30 PowerShell responses |
| `agents-steady` | Ten simulated agents for 60 seconds, one visible |
| `tabs` | Thirty switches between ten busy terminals |
| `split-drag` | Three six-second divider drags between two busy terminals |
| `fs-churn` | A separate writer edits synthetic source files and generates build output |
| `lifecycle` | Manual minimize, restore, tab closure and return to idle |

Keep the window in front and leave input alone during automatic runs. For
`lifecycle`, wait until all ten tabs have opened and the first shell has
been active for ten seconds. Minimize the lab for 15 seconds to allow
one uninterrupted ten-second sample. Restore it,
wait three seconds, then close only the nine simulated agent tabs using
the app's controls. Leave the first shell visible until the lab exits.
Only the last 20 seconds of the 30-second idle tail count toward CPU in
this manual run. Keep manual results separate.

The runner writes a local `report.json` under `%USERPROFILE%\TeraxAppLab`.
Launch starts just before process creation. First-shell latency estimates
when the page first read a computed PowerShell answer, using the two
clocks reported at the phase boundary. This includes focus and readiness
checks at up to 50 ms intervals. Report arrival is recorded separately.
Echo samples run from submission through buffer observation and the next
animation callback. The report includes read counts, animation intervals
and process sampling cost. Only WebGPU reports renderer submissions.
Physical presentation, energy and GPU use are unavailable.

The runner verifies the browser PID and profile on every phase. It samples
the job once per second and at each phase, including WebView2, PTYs and
helpers. CPU includes exited children. 100% is one logical core. Peaks
are sampled. Only private bytes are summed. Working sets stay per process
because pages can be shared. The external churn writer is excluded.

For comparison, use the same lab patch on public main and the candidate.
Keep the first launch of each separate, warm up, then alternate revisions
for at least three runs each. Keep the window, scale, runtime, renderer
and workload fixed. Compare medians, p95s and ranges across qualified
runs. Each group must use one revision and one binary digest. Discard
interrupted runs and exclude build time. Keep raw reports
local. The runner exits on missing samples or surviving processes.

```cmd
python -B scripts/app-lab/run.py --compare base1.json base2.json base3.json --candidate change1.json change2.json change3.json
```

## Running on macOS

```sh
# one scenario against this checkout (builds the bench app first; release, private target dir)
python3 scripts/app-lab/run.py --scenario tabs --target-dir /tmp/app-lab-target --report tabs.json

# measure a pristine revision that contains the app-lab driver
scripts/app-lab/export-tree.sh /tmp/app-lab-src HEAD
python3 scripts/app-lab/run.py --scenario tabs --source /tmp/app-lab-src --target-dir /tmp/app-lab-target

# export-tree reports when to install the exported revision's dependencies before running.

python3 scripts/app-lab/run.py --compare base.json [base2.json ...] --candidate cand.json
python3 scripts/app-lab/app_report.py report1.json report2.json    # one comparable line per report
```

Build time on an M4 (10 cores): cold release build including every dependency 2 min 14 s;
after a frontend or app change 88 to 90 s (the frontend itself 6 s). `--reuse-build` skips
the build, `--build-only` stops after it, `--app` runs a prebuilt `.app`.

Keep the machine awake and unlocked and do not touch the keyboard: the benchmark window must
stay visible, key and active. The orchestrator holds a display-sleep assertion
(`caffeinate -d -i -u`), refuses to start while another benchmark window (renderer lab, a second
app lab) is running or the session is locked, asks the page to bring the window back and report
a phase again when focus was taken (`qualification.retried`), and marks anything that still is
not a valid sample (`qualification.failures`). Building is fine alongside a run; CPU numbers are
not.

## Scenarios

| `--scenario` | What it does |
| --- | --- |
| `tabs` | shell tab plus agent tab (`--variant`: `sa` default, `saps` = shell, agent, split agent pair, shell, or any string of `s` shell, `b` block-mode shell, `a` agent, `p` split pair); switches `--cycles` (40) times with `--dwell-ms` (3000) dwell; baseline, one sample per switch, +10/+30 s idle |
| `resize` | one agent tab; 3 cycles of 120 live-resize steps (shrink then grow) through the web view's `viewWillStartLiveResize` / `viewDidEndLiveResize` |
| `occlusion` | window ordered out and back 20 times (3 s hidden, 2 s visible) |
| `agents-steady` | 1 visible plus 6 hidden agent tabs for 60 s |
| `idle` | one idle shell for 30 s |
| `split-drag` | synthetic native pointer drags across a divider between two live terminal panes |
| `fs-churn` | a terminal workload and recurring source edits and builds with explorer directories expanded |
| `input` | real key events and input-method calls into a raw-mode PTY reader; pass/fail lines in `page.log` (no measurements) |

Options that matter: `--window WxH` (default 1280x820 points), `--cwd-shell` / `--cwd-agent`
(different directories make the explorer and git panel follow the switch), `--vibrancy on|off`,
`--sampling light` (cheap counters only between full samples, see below), `--gc [private|alloc]`
(request a full garbage collection after the tail and sample again), `--instrument` (WebGPU, DOM
and IPC call counters with created/finalized wrapper counts), `--no-switch --hold-tab N`
(controls), `--toggle NAME=VALUE` (experiment toggles, below), `--iosurfaces` (every IOSurface
region from `vmmap -v`), `--valve EVERY_S:CHUNKS:MB` (allocation-pressure GC probe), `--probe`
(idle: remove one suspected wakeup source, e.g. `blur`), `--local-storage KEY=VALUE`.

### Experiment toggles

`--toggle NAME=VALUE` seeds `localStorage["terax:bench:NAME"]` before application startup.
The tab-switch experiment patch targets the original renderer. It applies to `cedc32c9`,
the first revision with the legacy app-lab driver and its `benchFlag` helpers.

```sh
scripts/app-lab/export-tree.sh /tmp/app-lab-exp cedc32c9
git -C /tmp/app-lab-exp apply "$PWD/scripts/app-lab/experiments/tab-switch-toggles.patch"
(cd /tmp/app-lab-exp && pnpm install --frozen-lockfile)
python3 scripts/app-lab/run.py --scenario tabs --variant saps --source /tmp/app-lab-exp \
    --target-dir /tmp/app-lab-target-exp --toggle fixed-backing=2560x1700
```

Toggles: `keep-attached` (surface stays in its pane when hidden), `keep-canvas` / `keep-gpu`
(do not release the canvas / buffers, atlas and canvas on hide), `keep-model` (skip
`releasePresentationResources`), `tab-display-none`, `fixed-backing=WxH` (every canvas gets one
backing size, so none is ever resized).

## Isolation

The bundle is `Terax App Lab.app` with the identifier `app.crynta.terax.app-lab`, launched with
its own `HOME` (so the control-server descriptor, shell-integration files and history never touch
the real user's) and `TERAX_BENCH_ISOLATED=1`. The bench binary refuses to start under the product
identifier or without that variable (`modules/bench.rs::guard`, unit tested), and the profile
directories for the lab identifier are removed before and after every run. The user's running app
is never touched. The shells are real login shells with an empty `HOME`; the agent is
`scripts/app-lab/agent-sim.mjs`, an Ink-like program (12-line region erased and rewritten every 80
ms, a spinner, 40 characters of token text every 50 ms, completed lines flushed into scrollback, a
bordered tool block every 7 s, 300 lines of history).

## What is measured

The scenario driver (`web/src/features/bench/`, mounted by `App.tsx` only when `__TERAX_BENCH__`) uses the app's
own tab actions (`setActiveId`, `newTab`, `newAgentGroupTab`, `splitActivePane`) and
`whenSessionReady` / `writeToSession`. Each phase posts an event to the orchestrator's local HTTP
server (the `scripts/pty-smoke` pattern); the page waits until the orchestrator has sampled.

- Exact processes: host, WebContent, GPU and Networking pids come from the web view itself
  (`_webProcessIdentifier` and friends, `bench_window snapshot`), so attribution is exact even
  with other WebKit apps running. Children of the host (shells, node) are accounted as `PTY-procs`.
- `footprint -j` with categories per process, kept compact: `WebKit malloc`, `IOSurface` (own,
  shared groups, `reclaimable`), owned unmapped graphics, `JS VM Gigacage`, and the rest. `vmmap`
  summary for WebContent and GPU, rusage V6 CPU, energy, wakeups, instructions and cycles per
  process (the lab's `procstats`), a 0.25 to 1 s timeline of the same counters, WindowServer CPU.
- In-app diagnostics per phase: WASM linear memory per instance, canvas pool counters, surface
  backing-store resizes, GPU buffer sizes, presentation state, DOM size. The JS heap cannot be read
  (`performance.memory` does not exist in WebKit).
- Native window control (`bench_window`): stepped live resize, order out/front, miniaturize,
  native sleep, activation, and `_garbageCollectJavaScriptObjectsForTesting` for `--gc`.

Full sampling (`footprint` + `vmmap`) suspends the target for about a second per sample; the
`light` mode keeps only the cheap timeline between full samples every `--full-every` cycles, which
showed the same growth as full sampling.

## Findings that shaped the current design

- Tab switches between differently sized panes resized a presented WebGPU canvas; WebKit keeps
  every retired swapchain until JavaScriptCore collects its wrappers (minutes). Fixed by the window
  canvas (one canvas per terminal area, only viewports change): 726 -> 218 MiB over 40 switches.
- Per-frame WebGPU wrappers pin ~13 KiB of native memory JavaScriptCore does not count (~20 MiB/min
  for a streaming agent). Fixed by `gpu/GcPressure.ts`.
- A focused textarea with a collapsed selection keeps WebKit's display link running (idle 3.1 % CPU,
  254 wakeups/s). Fixed by the input proxy's selected placeholder (0.24 %, ~11/s).
- During a live window resize WebKit allocates a viewport-sized page tile per step (an empty page
  peaks at ~420 MiB). Mitigated on macOS by pinning the document to a 512 px multiple while a drag
  runs (`modules/theme/livePageResize.ts`); at rest the shell composites only the page tile, the
  terminal textarea and the canvas.
- Resizing the model and PTY during a drag made shells and Ink agents redraw per step, duplicating
  prompts and agent regions. Fixed by one synchronized resize at gesture end (see
  `terminal-renderer-v2.md`, Resizing).

Judge memory by the timeline floor and the value after `--gc`: dead native objects are released
when garbage collection runs, so single samples vary between runs.

## Limits

macOS only, one display (2048x1152 points at 100 Hz here), fresh profile with default
preferences (vibrancy off), no AI panel traffic, a synthetic agent instead of Codex. Footprint
figures vary between runs because garbage collection timing decides when dead native objects
are released; compare medians of repeats and prefer the timeline floor and the after-GC value.
