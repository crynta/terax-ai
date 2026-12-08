import { beforeEach, describe, expect, it } from "vitest";
import {
  isAgentActivePty,
  phaseForSignal,
  useAgentActivityStore,
} from "./agentActivity";

describe("phaseForSignal", () => {
  it("maps lifecycle kinds to phases", () => {
    expect(phaseForSignal("started")).toBe("working");
    expect(phaseForSignal("working")).toBe("working");
    expect(phaseForSignal("attention")).toBe("attention");
    expect(phaseForSignal("finished")).toBe("finished");
    expect(phaseForSignal("exited")).toBe("exited");
  });

  it("ignores unknown kinds", () => {
    expect(phaseForSignal("bogus")).toBeNull();
    expect(phaseForSignal("")).toBeNull();
  });
});

describe("useAgentActivityStore", () => {
  beforeEach(() => useAgentActivityStore.setState({ phases: {}, agents: {} }));

  it("keeps a stable reference when the phase is unchanged", () => {
    const { setPhase } = useAgentActivityStore.getState();
    setPhase(1, "working");
    const first = useAgentActivityStore.getState().phases;
    setPhase(1, "working");
    // No churn on repeated identical signals, so subscribers do not re-render.
    expect(useAgentActivityStore.getState().phases).toBe(first);
  });

  it("drops a pty's phase and agent on clear", () => {
    const { setPhase, setAgent, clear } = useAgentActivityStore.getState();
    setPhase(1, "attention");
    setAgent(1, "antigravity");
    clear(1);
    const state = useAgentActivityStore.getState();
    expect(1 in state.phases).toBe(false);
    expect(1 in state.agents).toBe(false);
  });

  it("acknowledges attention without losing active agent state", () => {
    const { setPhase, setAgent, acknowledgeAttention } =
      useAgentActivityStore.getState();
    setPhase(1, "attention");
    setAgent(1, "antigravity");
    setPhase(2, "working");
    const agents = useAgentActivityStore.getState().agents;

    acknowledgeAttention([1, 2, 3]);

    const state = useAgentActivityStore.getState();
    expect(state.phases).toEqual({ 1: "idle", 2: "working" });
    expect(state.agents).toBe(agents);
    expect(isAgentActivePty(1)).toBe(true);
    expect(state.agents[1]).toBe("antigravity");
  });
});
