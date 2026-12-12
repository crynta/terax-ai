import type { Tab_Serialize } from "@/core/commands";
import { afterEach, expect, it, vi } from "vitest";
import { startBenchDriver } from "../driver";
import type { BenchAppApi, BenchConfig } from "../types";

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
  Reflect.deleteProperty(window, "__teraxBenchConfig");
});

it("runs the tab scenario with a native agent tab and reports the tab after switching", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  const config: BenchConfig = {
    scenario: {
      name: "tabs",
      agentCommand: "agent-sim",
      cycles: 1,
      dwellMs: 20,
    },
    reportUrl: "http://localhost:9876",
    identifier: "app.crynta.terax.lab",
  };
  Object.assign(window, { __teraxBenchConfig: config });
  invoke.mockResolvedValue({
    ok: true,
    appActive: true,
    key: true,
    occlusionVisible: true,
  });
  const events: Array<{
    phase: string;
    diag: { tabs: Array<{ id: number; active: boolean }> };
  }> = [];
  vi.stubGlobal("fetch", async (_url: string, options: RequestInit) => {
    events.push(JSON.parse(String(options.body)));
    return { ok: true, json: async () => ({}) };
  });
  const tabs = [terminalTab(1)];
  let activeId = 1;
  const openTab = vi.fn(async () => {
    tabs.push(terminalTab(2));
    activeId = 2;
    return 2;
  });
  const write = vi.fn(() => true);
  const app: BenchAppApi = {
    tabs,
    get activeId() {
      return activeId;
    },
    async setActiveId(id) {
      activeId = id;
    },
    openTab,
    splitActivePane: async () => null,
    sessionReady: async () => undefined,
    readBuffer: async () => "Thinking",
    write,
    setWindowVibrancy: async () => undefined,
    readClipboard: async () => null,
    writeClipboard: async () => undefined,
    terminalDiagnostics: () => ({}),
  };

  const run = startBenchDriver(app);
  await vi.runAllTimersAsync();
  await run;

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
