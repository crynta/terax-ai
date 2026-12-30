import type { OpenTab_Deserialize, Tab_Serialize } from "@/core/commands";

/** The workspace actions and terminal instrumentation used by the lab. */
export type BenchAppApi = {
  readonly tabs: readonly Tab_Serialize[];
  readonly activeId: number | null;
  setActiveId(id: number): Promise<void>;
  openTab(tab: OpenTab_Deserialize): Promise<number>;
  splitActivePane(
    tabId: number,
    direction: "row" | "col",
  ): Promise<number | null>;
  sessionReady(leafId: number): Promise<void>;
  readBuffer(leafId: number, maxLines: number): Promise<string | null>;
  write(leafId: number, text: string): boolean;
  setWindowVibrancy(enabled: boolean): Promise<void>;
  readClipboard(): Promise<string | null>;
  writeClipboard(text: string): Promise<void>;
  terminalDiagnostics(): Record<string, unknown>;
};

/** One scenario, as written by scripts/app-lab/run.py into TERAX_BENCH_SCENARIO. */
export type BenchScenario = {
  windows?: boolean;
  manualLifecycle?: boolean;
  name:
    | "tabs"
    | "resize"
    | "split-drag"
    | "occlusion"
    | "agents-steady"
    | "idle"
    | "fs-churn"
    | "input";
  /** tabs: "2" (shell + agent) or "4" (shell, agent, agent+shell split, shell). */
  variant?: string;
  /** Shell command that starts the synthetic agent (see scripts/app-lab/agent-sim.mjs). */
  agentCommand: string;
  window?: { width: number; height: number };
  cycles?: number;
  dwellMs?: number;
  hiddenMs?: number;
  visibleMs?: number;
  durationS?: number;
  warmupS?: number;
  hiddenAgents?: number;
  /** split-drag: seconds of divider motion per drag, and its amplitude as a share of the pane area. */
  dragS?: number;
  dragAmplitude?: number;
  /** split-drag: mouse sample rate of the synthetic drag (Hz). */
  mouseHz?: number;
  /** resize: grow the window before shrinking it (takes it past the size the canvas was allocated for). */
  growFirst?: boolean;
  steps?: number;
  stepPoints?: number;
  stepIntervalMs?: number;
  live?: boolean;
  /** Working directories of new shell and agent tabs (the first tab uses the launch directory). */
  cwds?: { shell?: string; agent?: string };
  /** After the idle tail, request a full garbage collection (WebKit's testing SPI, or allocation pressure from the page) and sample again. */
  gc?: "private" | "alloc";
  /** idle: suspected wakeup source to remove before measuring ("blur" the focused element, "caret-transparent"). */
  probe?: string;
  /** Mitigation probe (see ScenarioRun.startValve): periodic allocation pressure. */
  valve?: { everyS: number; chunks: number; chunkMb: number };
  /** tabs: index (0-based, creation order) of the tab shown at baseline; default 0. */
  holdTab?: number;
  /** tabs control: run the same loop without ever switching tabs. */
  noSwitch?: boolean;
  /** idle, fs-churn: take a full sample every this many seconds (`tick-N`, with the layer tree). */
  tickS?: number;
  /** fs-churn: frontend directories to expand in the fixture. */
  fsSourceDirs?: string[];
  /** fs-churn: the orchestrator moves another application to the front; samples need no key window. */
  unfocused?: boolean;
  /** Patch WebGPU/DOM prototypes with lifecycle counters (web/src/features/bench/gpuCounters.ts). */
  instrument?: boolean;
  /** Application preferences to set through the app's own store before the scenario starts. */
  prefs?: { windowVibrancy?: boolean };
  /** localStorage entries to set (null removes) before the application starts. */
  localStorage?: Record<string, string | null>;
};

export type BenchConfig = {
  scenario: BenchScenario | null;
  reportUrl: string | null;
  identifier: string;
};
