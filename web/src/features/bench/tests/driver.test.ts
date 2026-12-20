import type { Tab_Serialize } from "@/core/commands";
import { afterEach, expect, it, vi } from "vitest";
import type { BenchAppApi, BenchConfig, BenchScenario } from "../types";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

function terminalTab(id: number): Tab_Serialize {
  return {
    id,
    kind: "terminal",
    title: "Terminal",
    cold: false,
    cwd: null,
    private: false,
    blocks: false,
    activeLeafId: id * 10,
    customTitle: null,
    tree: { kind: "leaf", id: id * 10, slotId: null, cwd: null },
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
  Reflect.deleteProperty(window, "__teraxBenchConfig");
});

async function runScenario(
  scenario: BenchScenario,
  respond = true,
  interrupt?: () => void,
  gesture?: (phase: string, tabs: Tab_Serialize[]) => void,
  initiallyHidden = false,
) {
  vi.resetModules();
  const { startBenchDriver } = await import("../driver");
  vi.useFakeTimers();
  if (scenario.windows && !scenario.manualLifecycle) {
    let visible = !initiallyHidden;
    vi.spyOn(document, "hidden", "get").mockImplementation(() => !visible);
    vi.spyOn(document, "hasFocus").mockImplementation(() => visible);
    if (initiallyHidden)
      setTimeout(() => {
        visible = true;
        document.dispatchEvent(new Event("visibilitychange"));
        window.dispatchEvent(new Event("focus"));
      }, 50);
  }
  const config: BenchConfig = {
    scenario,
    reportUrl: "http://localhost:9876",
    identifier: "app.crynta.terax.lab",
  };
  Object.assign(window, { __teraxBenchConfig: config });
  invoke.mockClear().mockResolvedValue({
    ok: true,
    appActive: true,
    key: true,
    occlusionVisible: true,
  });
  const events: Array<{
    phase: string;
    uptimeMs: number;
    writes: number;
    diag: { tabs: Array<{ id: number; active: boolean }> };
  }> = [];
  const tabs = [terminalTab(1)];
  let activeId = 1;
  let output = "";
  let reads = 0;
  const openTab = vi.fn(async () => {
    activeId = tabs.length + 1;
    tabs.push(terminalTab(activeId));
    return activeId;
  });
  const write = vi.fn((_: number, text: string) => {
    output = text;
    reads = 0;
    return true;
  });
  const app: BenchAppApi = {
    tabs,
    get activeId() {
      return activeId;
    },
    async setActiveId(id) {
      activeId = id;
    },
    openTab,
    splitActivePane: async () => 11,
    sessionReady: async () => undefined,
    async readBuffer(_, maxLines) {
      if (output.startsWith(scenario.agentCommand)) return "Thinking";
      if (!respond) {
        await new Promise((resolve) => setTimeout(resolve, 500));
        return output;
      }
      if (++reads === 1) return output;
      const reply = output.replace("'+'", "").replaceAll("'", "").trim();
      return [reply, ...Array(32).fill("")].slice(-maxLines).join("\n");
    },
    write,
    setWindowVibrancy: async () => undefined,
    readClipboard: async () => null,
    writeClipboard: async () => undefined,
    terminalDiagnostics: () => ({}),
  };
  vi.stubGlobal("fetch", async (_url: string, options: RequestInit) => {
    events.push({
      ...JSON.parse(String(options.body)),
      writes: write.mock.calls.length,
    });
    if (interrupt && events.at(-1)?.phase === "measure-start")
      setTimeout(interrupt, 20);
    gesture?.(events.at(-1)?.phase ?? "", tabs);
    return { ok: true, json: async () => ({}) };
  });
  const run = startBenchDriver(app);
  await vi.runAllTimersAsync();
  await run;
  return { events, openTab, write };
}

it("runs the tab scenario with a native agent tab and reports the tab after switching", async () => {
  const { events, openTab, write } = await runScenario({
    name: "tabs",
    agentCommand: "agent-sim",
    cycles: 1,
    dwellMs: 20,
  });
  expect(openTab).toHaveBeenCalledExactlyOnceWith({
    kind: "agentGroup",
    cwd: undefined,
    title: "agent",
    instances: 1,
  });
  expect(write).toHaveBeenCalledExactlyOnceWith(20, "agent-sim --seed 2\r");
  expect(events.map((event) => event.phase)).toEqual([
    "blank",
    "setup",
    "baseline",
    "switch-1",
    "cycles-complete",
    "end+10s",
    "end+30s",
    "done",
  ]);
  expect(
    events.find((event) => event.phase === "switch-1")?.diag.tabs,
  ).toMatchObject([
    { id: 1, active: false },
    { id: 2, active: true },
  ]);
  expect(invoke).toHaveBeenLastCalledWith("bench_exit");
});

async function windowsRun(
  name: BenchScenario["name"],
  options: Partial<BenchScenario> = {},
  respond = true,
) {
  const { events, write } = await runScenario(
    {
      name,
      windows: true,
      agentCommand: "node.exe .\\agent-sim.mjs",
      durationS: 1,
      warmupS: 0,
      ...options,
    },
    respond,
  );
  return {
    events,
    writes: write.mock.calls.map(([, text]) => text),
    leaves: write.mock.calls.map(([id]) => id),
  };
}

it("observes a PowerShell response at startup and samples echoes outside Windows idle", async () => {
  const { events, writes } = await windowsRun("idle", {
    window: { width: 1200, height: 800 },
    tickS: 0.1,
  });
  expect(events.map((e) => e.phase)).toEqual([
    "shell-ready",
    "setup-complete",
    "measure-start",
    "measure-end",
    "echo",
    "done",
  ]);
  expect(events[0].uptimeMs).toBeLessThan(1500);
  expect(events[0]).toMatchObject({
    driverStartMs: 0,
    sessionReadyMs: 0,
    inputMs: 0,
    observedMs: 1,
    bufferReads: 2,
  });
  expect(
    invoke.mock.calls.map(([, arg]) => arg?.action.cmd).filter(Boolean),
  ).toEqual(["snapshot", "setSize", ...Array(5).fill("snapshot")]);
  expect(events[2].writes).toBe(1);
  expect(events[3].writes).toBe(1);
  expect(events[4]).toMatchObject({
    bufferMs: { n: 30, p50: 1, p95: 1 },
    nextRafMs: { n: 30, p50: 16, p95: 16 },
    bufferReads: 60,
    smooth: { rafIntervalMs: { n: 30 } },
  });
  expect(new Set(writes).size).toBe(31);
});

it("waits for the initial window to appear before testing the shell", async () => {
  const { events } = await runScenario(
    {
      name: "idle",
      windows: true,
      agentCommand: "agent",
      durationS: 1,
      warmupS: 0,
    },
    true,
    undefined,
    undefined,
    true,
  );
  expect(events[0]).toMatchObject({
    phase: "shell-ready",
    interrupted: false,
    inputMs: 50,
  });
  expect(events.at(-1)?.phase).toBe("done");
});

it("rejects terminal input alone as proof of PowerShell startup", async () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  const { events } = await windowsRun("idle", {}, false);
  expect(events).toMatchObject([
    { phase: "error", error: "Error: PowerShell reply timed out" },
  ]);
  expect(invoke).toHaveBeenLastCalledWith("bench_exit");
});

it.each(["agents-steady", "tabs"] as const)(
  "runs ten independent Windows PTYs for %s",
  async (name) => {
    const { events, leaves } = await windowsRun(name, {
      variant: "aaaaaaaaaa",
      cycles: 2,
      dwellMs: 80,
    });
    expect(new Set(leaves).size).toBe(10);
    expect(events[0].phase).toBe("shell-ready");
    expect(events.at(-1)?.phase).toBe("done");
    const end = name === "tabs" ? "cycles-complete" : "measure-end";
    expect(events.find((e) => e.phase === end)).toMatchObject({
      smooth: { rafIntervalMs: { p50: 16 } },
    });
    if (name === "tabs")
      expect(events.filter((e) => e.phase.startsWith("switch-"))).toMatchObject(
        [{ tab: 2 }, { tab: 3 }],
      );
    else expect(events[1]).toMatchObject({ hiddenAgents: 9 });
  },
);

it("observes the manual minimize and close sequence without issuing window commands", async () => {
  let hidden = false;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  vi.spyOn(document, "hasFocus").mockImplementation(() => !hidden);
  const { events, write } = await runScenario(
    {
      name: "tabs",
      windows: true,
      manualLifecycle: true,
      variant: "saaaaaaaaa",
      agentCommand: "agent",
      cycles: 1,
    },
    true,
    undefined,
    (phase, tabs) => {
      if (phase === "setup") hidden = true;
      if (phase === "minimized") hidden = false;
      if (phase === "restored") tabs.splice(1);
    },
  );
  expect(events.map((e) => e.phase)).toEqual([
    "shell-ready",
    "setup",
    "minimized",
    "restored",
    "closed",
    "end+10s",
    "end+30s",
    "done",
  ]);
  expect(events.at(-1)?.diag.tabs).toHaveLength(1);
  expect(write.mock.calls).toHaveLength(10);
  expect(
    invoke.mock.calls.every(
      ([cmd, arg]) => cmd === "bench_exit" || arg?.action.cmd === "snapshot",
    ),
  ).toBe(true);
});

const split =
  '<div data-slot="resizable-panel-group"><div data-pane-leaf="10"></div><div data-slot="resizable-handle"></div></div>';

it("drags the Windows divider with two active agents", async () => {
  vi.stubGlobal(
    "PointerEvent",
    class extends PointerEvent {
      constructor(type: string, init: PointerEventInit) {
        super(type, { ...init, view: null });
      }
    },
  );
  document.body.innerHTML = split;
  const { events, writes, leaves } = await windowsRun("split-drag", {
    cycles: 1,
    dragS: 0.1,
    mouseHz: 100,
  });
  expect(leaves).toEqual([10, 10, 11]);
  expect(writes.slice(1)).toEqual([
    "node.exe .\\agent-sim.mjs\r",
    "node.exe .\\agent-sim.mjs --seed 2\r",
  ]);
  expect(events.find((e) => e.phase === "drag-1")).toMatchObject({
    drag: { sent: 10 },
  });
  expect(events.at(-1)?.phase).toBe("done");
});

it("stops the frame probe if a divider gesture fails", async () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.stubGlobal(
    "PointerEvent",
    class {
      constructor() {
        throw new Error("Interrupted drag");
      }
    },
  );
  document.body.innerHTML = split;
  const { events } = await windowsRun("split-drag");
  expect(events.at(-1)).toMatchObject({
    phase: "error",
    error: "Error: Interrupted drag",
  });
  expect(vi.getTimerCount()).toBe(0);
});

it.each(["blur", "visibilitychange"])(
  "rejects transient %s between Windows samples",
  async (event) => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const { events } = await runScenario(
      {
        windows: true,
        name: "idle",
        agentCommand: "agent",
        durationS: 1,
        warmupS: 0,
      },
      true,
      () => {
        (event === "blur" ? window : document).dispatchEvent(new Event(event));
        window.dispatchEvent(new Event("focus"));
      },
    );
    expect(events[2]).toMatchObject({
      phase: "measure-start",
      interrupted: false,
    });
    expect(events[3]).toMatchObject({
      phase: "measure-end",
      interrupted: true,
    });
    expect(events.at(-1)?.phase).toBe("error");
  },
);

it("leaves Windows file churn to the runner and opens the requested fixture", async () => {
  const row = document.createElement("button");
  row.dataset.fsPath = "C:\\lab\\fixture";
  document.body.append(row);
  const { events, writes } = await windowsRun("fs-churn", {
    fsSourceDirs: ["fixture"],
  });
  expect(writes).toHaveLength(1);
  expect(events[1]).toMatchObject({ expanded: ["fixture"] });
  expect(events[2]).toMatchObject({ phase: "measure-start", churn: true });
  expect(events.at(-1)?.phase).toBe("done");
});
