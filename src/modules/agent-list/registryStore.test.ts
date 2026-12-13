import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentModelEvent } from "@/modules/agents/model";
import { emptyRegistry } from "@/modules/agents/model";
import {
  stalePtys,
  subscribeTurnSeen,
  useAgentRegistry,
} from "./registryStore";

const PTY = 7;
let clock = 0;

function hook(kind: "session-start" | "prompt" | "stop" | "session-end") {
  clock += 10;
  const event: AgentModelEvent = {
    type: "hook",
    event: { paneId: 1, ptyId: PTY, agent: "claude", kind, at: clock },
  };
  useAgentRegistry.getState().dispatch(event);
}

function acknowledge(ptyId = PTY) {
  clock += 10;
  useAgentRegistry
    .getState()
    .dispatch({ type: "acknowledge", ptyId, at: clock });
}

afterEach(() => useAgentRegistry.setState({ registry: emptyRegistry }));

describe("subscribeTurnSeen", () => {
  it("reports a finished turn once when it is seen", () => {
    const seen = vi.fn();
    const stop = subscribeTurnSeen(seen);
    hook("session-start");
    hook("prompt");
    acknowledge();
    hook("stop");
    expect(seen).not.toHaveBeenCalled();
    acknowledge();
    acknowledge();
    expect(seen.mock.calls).toEqual([[PTY]]);
    stop();
    hook("prompt");
    hook("stop");
    acknowledge();
    expect(seen).toHaveBeenCalledTimes(1);
  });

  it("does not report a turn that ended without being seen", () => {
    const seen = vi.fn();
    const stop = subscribeTurnSeen(seen);
    hook("session-start");
    hook("prompt");
    hook("stop");
    hook("session-end");
    acknowledge();
    acknowledge(99);
    expect(useAgentRegistry.getState().registry[PTY]?.state).toBe("idle");
    expect(seen).not.toHaveBeenCalled();
    stop();
  });
});

describe("stalePtys", () => {
  it("names agents whose PTY no pane holds, or whose pane closed", () => {
    hook("prompt");
    useAgentRegistry.getState().dispatch({
      type: "hook",
      event: { paneId: 2, ptyId: 8, agent: "claude", kind: "prompt", at: 1 },
    });
    useAgentRegistry.getState().dispatch({
      type: "hook",
      event: { paneId: 3, ptyId: 9, agent: "claude", kind: "prompt", at: 1 },
    });
    const { registry } = useAgentRegistry.getState();
    // PTY 7 was replaced by a respawn (its pane now holds another PTY), 9's pane closed.
    const leafOf = (ptyId: number) =>
      ptyId === 8 ? 20 : ptyId === 9 ? 30 : null;
    expect(stalePtys(registry, leafOf, new Set([10, 20]))).toEqual([7, 9]);
  });
});
