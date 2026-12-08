import { describe, expect, it } from "vitest";
import {
  NO_AGENT_STATUS,
  type TabPaneAgent,
  tabAgentStatus,
} from "./tabAgentStatus";

function pane(
  agent: string,
  state: TabPaneAgent["state"],
  extra: Partial<TabPaneAgent> = {},
): TabPaneAgent {
  return { agent, state, waitingReason: null, unread: false, ...extra };
}

describe("tabAgentStatus", () => {
  it("is the shared empty status for a tab without agents", () => {
    expect(tabAgentStatus([])).toBe(NO_AGENT_STATUS);
    expect(tabAgentStatus([undefined, undefined])).toBe(NO_AGENT_STATUS);
  });

  it("keeps the agent's icon in every state", () => {
    for (const state of [
      "starting",
      "working",
      "needs-approval",
      "needs-input",
      "error",
      "done",
      "idle",
    ] as const) {
      expect(tabAgentStatus([pane("claude", state)]).agent).toBe("claude");
    }
  });

  it("maps states to badges", () => {
    expect(tabAgentStatus([pane("codex", "working")]).badge).toBe("working");
    expect(tabAgentStatus([pane("codex", "needs-approval")]).badge).toBe(
      "needs-you",
    );
    expect(tabAgentStatus([pane("codex", "error")]).badge).toBe("needs-you");
    expect(tabAgentStatus([pane("codex", "done")]).badge).toBe("done");
    expect(tabAgentStatus([pane("codex", "idle")]).badge).toBeNull();
    expect(tabAgentStatus([pane("codex", "starting")]).badge).toBeNull();
  });

  it("does not badge Claude's idle reminder as needing you", () => {
    expect(
      tabAgentStatus([pane("claude", "needs-input", { waitingReason: "idle" })])
        .badge,
    ).toBeNull();
    expect(
      tabAgentStatus([
        pane("claude", "needs-input", { waitingReason: "permission" }),
      ]).badge,
    ).toBe("needs-you");
  });

  it("shows a seen turn marked unread as done", () => {
    expect(tabAgentStatus([pane("claude", "idle", { unread: true })])).toEqual({
      agent: "claude",
      badge: "done",
    });
  });

  it("shows working while a sub-agent runs after the turn ended", () => {
    const subagents = {
      a: { id: "a", type: "Explore", state: "running", startedAt: 1 },
    };
    expect(
      tabAgentStatus([pane("claude", "done", { subagents })]).badge,
    ).toBe("working");
  });

  it("takes the most urgent badge but the first pane's icon", () => {
    expect(
      tabAgentStatus([
        undefined,
        pane("codex", "done"),
        pane("claude", "needs-approval"),
        pane("grok", "working"),
      ]),
    ).toEqual({ agent: "codex", badge: "needs-you" });
    expect(
      tabAgentStatus([pane("codex", "done"), pane("claude", "working")]),
    ).toEqual({ agent: "codex", badge: "working" });
  });
});
