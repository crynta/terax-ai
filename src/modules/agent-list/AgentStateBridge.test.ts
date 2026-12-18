import {
  emptyRegistry,
  nextSubagentExpiry,
  SUBAGENT_STALE_MS,
} from "@/modules/agents/model";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const revision = { value: 0 };

vi.mock("@/modules/terminal", () => ({
  leafIdForPty: (ptyId: number) => (ptyId === 5 ? 50 : null),
  leafIds: () => [],
  leavesLookedAt: () => [],
  ptyIdForLeaf: (leafId: number) => (leafId === 50 ? 5 : null),
  subscribeAgentSignals: () => () => {},
  usePaneZoomStore: () => ({}),
  usePeekStore: () => null,
}));
vi.mock("@/modules/terminal/lib/terminalSessionApi", () => ({
  leafRevision: () => revision.value,
  ptyIdForLeaf: (leafId: number) => (leafId === 50 ? 5 : null),
}));
vi.mock("@/modules/control/agents", () => ({
  subscribeAgentEvents: () => () => {},
}));

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));

const {
  ACTIVITY_LOOK_RETRY_MS,
  ACTIVITY_LOOK_TIMEOUT_MS,
  expireSubagents,
  watchUnhookedAgents,
} = await import("./AgentStateBridge");
const { useAgentRegistry } = await import("./registryStore");

describe("watchUnhookedAgents", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("window", {
      addEventListener: () => {},
      removeEventListener: () => {},
    });
    useAgentRegistry.setState({ registry: emptyRegistry });
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    useAgentRegistry.setState({ registry: emptyRegistry });
  });

  it("reports each state it sets, so a turn ending on screen can be seen", () => {
    const changed = vi.fn();
    const stop = watchUnhookedAgents(changed);
    useAgentRegistry.getState().dispatch({
      type: "signal",
      signal: { id: 5, kind: "started", agent: "opencode" },
      at: Date.now() - 60_000,
    });
    // Output that keeps changing is work.
    for (let tick = 0; tick < 4; tick++) {
      revision.value += 1;
      vi.advanceTimersByTime(1000);
    }
    expect(useAgentRegistry.getState().registry[5]?.state).toBe("working");
    expect(changed).toHaveBeenCalledWith(5);
    changed.mockClear();
    // A still screen ends the turn.
    vi.advanceTimersByTime(5000);
    expect(useAgentRegistry.getState().registry[5]?.state).toBe("done");
    expect(changed).toHaveBeenCalledWith(5);
    stop();
  });
});

describe("expireSubagents", () => {
  const PTY = 7;
  const at = 1_000_000;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(at);
    invoke.mockReset();
    useAgentRegistry.setState({ registry: emptyRegistry });
    const { dispatch } = useAgentRegistry.getState();
    const hook = (kind: "prompt" | "subagent-start" | "stop", when: number) =>
      dispatch({
        type: "hook",
        event: {
          paneId: 70,
          ptyId: PTY,
          agent: "claude",
          kind,
          at: when,
          ...(kind === "subagent-start"
            ? { subagent: { id: "bg", type: "x", state: "running" as const } }
            : {}),
        },
      });
    hook("prompt", at);
    hook("subagent-start", at + 1);
    hook("stop", at + 2);
  });
  afterEach(() => {
    vi.useRealTimers();
    useAgentRegistry.setState({ registry: emptyRegistry });
  });

  const sub = () => useAgentRegistry.getState().registry[PTY]?.subagents.bg;

  it("keeps a sub-agent whose transcript is still written and waits again", async () => {
    const stop = expireSubagents();
    invoke.mockImplementation(async () => ({ bg: Date.now() - 1_000 }));
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    expect(invoke).toHaveBeenCalledWith("agent_subagent_activity", {
      pane: 70,
      ids: ["bg"],
    });
    expect(sub()?.state).toBe("running");
    const next = nextSubagentExpiry(useAgentRegistry.getState().registry);
    const written = at + 1 + SUBAGENT_STALE_MS - 1_000;
    expect(sub()?.activeAt).toBe(written);
    expect(next).toBe(written + SUBAGENT_STALE_MS);
    // The timer re-armed: the next look comes at the moved expiry.
    invoke.mockImplementation(async () => ({ bg: null }));
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS);
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(sub()).toMatchObject({ state: "done", expired: true });
    stop();
  });

  it("expires one whose transcript is silent", async () => {
    const stop = expireSubagents();
    invoke.mockImplementation(async () => ({ bg: at }));
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    expect(sub()).toMatchObject({ state: "done", expired: true });
    stop();
  });

  it("expires one without a transcript or when the look fails", async () => {
    const stop = expireSubagents();
    invoke.mockRejectedValue(new Error("pane gone"));
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    expect(sub()).toMatchObject({ state: "done", expired: true });
    stop();
  });

  it("holds only the terminal whose look hangs, without asking it twice", async () => {
    const { dispatch } = useAgentRegistry.getState();
    const other = PTY + 1;
    const hook = (kind: "prompt" | "subagent-start" | "stop", when: number) =>
      dispatch({
        type: "hook",
        event: {
          paneId: 80,
          ptyId: other,
          agent: "claude",
          kind,
          at: when,
          ...(kind === "subagent-start"
            ? { subagent: { id: "bg", type: "x", state: "running" as const } }
            : {}),
        },
      });
    hook("prompt", at);
    hook("subagent-start", at + 1);
    hook("stop", at + 2);
    const otherSub = () =>
      useAgentRegistry.getState().registry[other]?.subagents.bg;
    const stop = expireSubagents();
    invoke.mockImplementation((_: string, args: { pane: number }) =>
      args.pane === 70 ? new Promise(() => {}) : Promise.resolve({ bg: null }),
    );
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    await vi.advanceTimersByTimeAsync(ACTIVITY_LOOK_TIMEOUT_MS);
    expect(sub()?.state).toBe("running");
    expect(otherSub()).toMatchObject({ state: "done", expired: true });
    await vi.advanceTimersByTimeAsync(ACTIVITY_LOOK_RETRY_MS * 3);
    const asked = invoke.mock.calls.filter(
      ([, args]) => (args as { pane: number }).pane === 70,
    );
    expect(asked).toHaveLength(1);
    expect(sub()?.state).toBe("running");
    // Silent for a whole bound: the look counts as failed.
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS);
    expect(sub()).toMatchObject({ state: "done", expired: true });
    stop();
  });

  it("never expires a sub-agent that a look still out did not ask about", async () => {
    const { dispatch } = useAgentRegistry.getState();
    dispatch({
      type: "hook",
      event: {
        paneId: 70,
        ptyId: PTY,
        agent: "claude",
        kind: "subagent-start",
        at: at + 1,
        subagent: { id: "late", type: "x", state: "running" as const },
      },
    });
    // It wrote later, so it falls due only after the first look went out.
    dispatch({
      type: "subagent-activity",
      ptyId: PTY,
      id: "late",
      at: at + 30_000,
    });
    const late = () =>
      useAgentRegistry.getState().registry[PTY]?.subagents.late;
    const stop = expireSubagents();
    let answer: (value: unknown) => void = () => {};
    invoke.mockImplementation(
      () => new Promise((resolve) => (answer = resolve)),
    );
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    expect(invoke).toHaveBeenLastCalledWith("agent_subagent_activity", {
      pane: 70,
      ids: ["bg"],
    });
    await vi.advanceTimersByTimeAsync(
      ACTIVITY_LOOK_TIMEOUT_MS + ACTIVITY_LOOK_RETRY_MS,
    );
    // The second check reuses the look still out, which then answers for bg only.
    answer({ bg: null });
    await vi.advanceTimersByTimeAsync(0);
    expect(late()?.state).toBe("running");
    stop();
  });

  it("asks again after a look that hung finally answers", async () => {
    const stop = expireSubagents();
    let answer: (value: unknown) => void = () => {};
    invoke.mockImplementation(
      () => new Promise((resolve) => (answer = resolve)),
    );
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    await vi.advanceTimersByTimeAsync(ACTIVITY_LOOK_TIMEOUT_MS);
    expect(sub()?.state).toBe("running");
    answer({ bg: Date.now() });
    invoke.mockImplementation(async () => ({ bg: null }));
    await vi.advanceTimersByTimeAsync(0);
    expect(sub()?.state).toBe("running");
    await vi.advanceTimersByTimeAsync(
      SUBAGENT_STALE_MS + ACTIVITY_LOOK_RETRY_MS,
    );
    expect(sub()).toMatchObject({ state: "done", expired: true });
    stop();
  });

  it("does nothing after it was stopped mid-look", async () => {
    const stop = expireSubagents();
    let answer: (value: unknown) => void = () => {};
    invoke.mockImplementation(
      () => new Promise((resolve) => (answer = resolve)),
    );
    await vi.advanceTimersByTimeAsync(SUBAGENT_STALE_MS + 1);
    stop();
    answer({ bg: null });
    await vi.advanceTimersByTimeAsync(0);
    expect(sub()?.state).toBe("running");
  });
});
