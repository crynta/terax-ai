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
  gesture?: (phase: string, tabs: Tab_Serialize[], app: BenchAppApi) => void,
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
    terminalDiagnostics: () => ({
      ghosttySessions: Array.from(
        document.querySelectorAll<HTMLElement>("[data-pane-leaf]"),
        ({ dataset }) => ({
          leafId: Number(dataset.paneLeaf),
          model: { cols: Number(dataset.cols), rows: 20 },
        }),
      ),
    }),
  };
  vi.stubGlobal("fetch", async (_url: string, options: RequestInit) => {
    events.push({
      ...JSON.parse(String(options.body)),
      writes: write.mock.calls.length,
    });
    if (interrupt && events.at(-1)?.phase === "measure-start")
      setTimeout(interrupt, 20);
    gesture?.(events.at(-1)?.phase ?? "", tabs, app);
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

async function manualRun(failure?: string) {
  let hidden = false;
  const visibility = (value: boolean) => {
    hidden = value;
    if (hidden) window.dispatchEvent(new Event("blur"));
    document.dispatchEvent(new Event("visibilitychange"));
    if (!hidden) window.dispatchEvent(new Event("focus"));
  };
  const interrupt = () => {
    window.dispatchEvent(new Event("blur"));
    window.dispatchEvent(new Event("focus"));
  };
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  vi.spyOn(document, "hasFocus").mockImplementation(() => !hidden);
  return runScenario(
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
    (phase, tabs, app) => {
      if (phase === "setup") {
        if (failure === "wrong tab") void app.setActiveId(2);
        setTimeout(() => visibility(true), 100);
        setTimeout(() => visibility(false), failure === "short" ? 7100 : 12100);
        if (failure === "blink") {
          setTimeout(() => visibility(false), 6100);
          setTimeout(() => visibility(true), 6200);
        }
        if (failure === "return") setTimeout(interrupt, 12200);
      }
      if (phase === "restored") {
        if (failure === "wrong tab") void app.setActiveId(1);
        if (failure === "close") setTimeout(interrupt, 20);
        if (failure === "replacement")
          Object.assign(tabs[0], { activeLeafId: 99 });
        setTimeout(() => tabs.splice(1), 100);
      }
      if (phase === "closed" && failure === "late replacement")
        Object.assign(tabs[0], { activeLeafId: 99 });
    },
  );
}

it("observes the manual minimize and close sequence without issuing window commands", async () => {
  const { events, write } = await manualRun();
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
  expect(events[2]).toMatchObject({ hiddenMs: 10000 });
  expect(events[3]).toMatchObject({ hiddenMs: 12000 });
  expect(events.at(-1)?.diag.tabs).toMatchObject([{ id: 1, active: true }]);
  expect(write.mock.calls).toHaveLength(10);
  expect(
    invoke.mock.calls.every(
      ([cmd, arg]) => cmd === "bench_exit" || arg?.action.cmd === "snapshot",
    ),
  ).toBe(true);
});

it.each([
  "short",
  "blink",
  "return",
  "close",
  "wrong tab",
  "replacement",
  "late replacement",
])("rejects an invalid manual lifecycle (%s)", async (failure) => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  const { events } = await manualRun(failure);
  expect(events.at(-1)?.phase).toBe("error");
});

function divider(mode = "move") {
  vi.stubGlobal(
    "PointerEvent",
    class extends PointerEvent {
      constructor(type: string, init: PointerEventInit) {
        super(type, { ...init, view: null });
      }
    },
  );
  document.body.innerHTML =
    '<div data-slot="resizable-panel-group"><div data-pane-leaf="10" data-cols="50"></div><div data-slot="resizable-handle"></div><div data-pane-leaf="11" data-cols="50"></div></div>';
  const el = document.querySelector<HTMLElement>(
    "[data-slot=resizable-handle]",
  );
  if (!el || mode === "empty") return;
  let x = 500;
  Object.defineProperty(el.parentElement, "clientWidth", { value: 1000 });
  vi.spyOn(el, "getBoundingClientRect").mockImplementation(
    () => new DOMRect(x - 1, 0, 2, 400),
  );
  if (mode === "inert") return;
  el.addEventListener("pointerdown", () =>
    document.addEventListener(
      "pointerup",
      (event) => {
        x = event.clientX;
        if (mode === "stale") return;
        const [left, right] =
          document.querySelectorAll<HTMLElement>("[data-pane-leaf]");
        left.dataset.cols = String(x / 10);
        right.dataset.cols = String((1000 - x) / 10);
      },
      { once: true },
    ),
  );
}

it("drags the Windows divider with two active agents", async () => {
  divider();
  const { events, writes, leaves } = await windowsRun("split-drag", {
    cycles: 2,
    dragS: 0.1,
    mouseHz: 100,
  });
  expect(leaves).toEqual([10, 10, 11]);
  expect(writes.slice(1)).toEqual([
    "node.exe .\\agent-sim.mjs\r",
    "node.exe .\\agent-sim.mjs --seed 2\r",
  ]);
  expect(events.find((e) => e.phase === "drag-1")).toMatchObject({
    drag: {
      sent: 10,
      beforePx: 500,
      afterPx: 600,
      beforeCells: [50, 50],
      afterCells: [60, 40],
    },
  });
  expect(events.find((e) => e.phase === "drag-2")).toMatchObject({
    drag: {
      beforePx: 600,
      afterPx: 500,
      beforeCells: [60, 40],
      afterCells: [50, 50],
    },
  });
  expect(events.at(-1)?.phase).toBe("done");
});

it.each(["empty", "inert", "stale"])(
  "rejects unverified divider movement (%s)",
  async (mode) => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    divider(mode);
    const { events } = await windowsRun("split-drag", {
      cycles: 1,
      dragS: 0.1,
      mouseHz: 100,
    });
    expect(events.at(-1)?.phase).toBe("error");
    expect(events.some((e) => e.phase.startsWith("drag-"))).toBe(false);
  },
);

it("stops the frame probe if a divider gesture fails", async () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  divider("inert");
  vi.stubGlobal(
    "PointerEvent",
    class {
      constructor() {
        throw new Error("Interrupted drag");
      }
    },
  );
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

function explorerRow(path: string, expanded?: boolean) {
  const row = document.createElement("button");
  row.dataset.fsPath = `C:\\lab\\${path}`;
  row.setAttribute("role", "treeitem");
  if (expanded !== undefined)
    row.setAttribute("aria-expanded", String(expanded));
  vi.spyOn(row, "getBoundingClientRect").mockReturnValue(
    new DOMRect(10, 10, 200, 24),
  );
  document.body.append(row);
  return row;
}

it("keeps an open folder and verifies each Windows fixture before measuring churn", async () => {
  const open = explorerRow("web", true);
  const click = vi.spyOn(open, "click");
  explorerRow("web\\fixture.ts");
  const closed = explorerRow("web\\src", false);
  closed.onclick = () => {
    closed.setAttribute("aria-expanded", "true");
    setTimeout(() => explorerRow("web\\src\\fixture.ts"), 200);
  };
  const { events, writes } = await windowsRun("fs-churn", {
    fsSourceDirs: ["web", "web/src"],
  });
  expect(click).not.toHaveBeenCalled();
  expect(writes).toHaveLength(1);
  expect(events[1]).toMatchObject({ expanded: ["web", "web/src"] });
  expect(events[2]).toMatchObject({ phase: "measure-start", churn: true });
  expect(events.at(-1)?.phase).toBe("done");
});

it.each(["inert", "wrong folder", "hidden", "directory"])(
  "rejects an unverified churn directory (%s)",
  async (mode) => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    explorerRow("web", mode !== "inert");
    const file = explorerRow(
      mode === "wrong folder" ? "other\\fixture.ts" : "web\\fixture.ts",
    );
    if (mode === "hidden") file.hidden = true;
    if (mode === "directory") file.setAttribute("aria-expanded", "false");
    const { events } = await windowsRun("fs-churn", { fsSourceDirs: ["web"] });
    expect(events.some((e) => e.phase === "measure-start")).toBe(false);
    expect(events.at(-1)?.phase).toBe("error");
  },
);
