import type { AgentHookEvent } from "@/modules/agents/model";
import { describe, expect, it } from "vitest";
import {
  applyDecisionEvent,
  decisionSummary,
  latestDecision,
  type PhoneDecision,
  parseDecide,
  visibleDecisions,
} from "./decisions";

function event(
  kind: AgentHookEvent["kind"],
  paneId: number,
  permission?: AgentHookEvent["permission"],
): AgentHookEvent {
  return { paneId, ptyId: 1, agent: "claude", kind, permission, at: 5 };
}

const request = (id: string, pane: number, suggestions: string[] = []) =>
  event("permission-request", pane, {
    requestId: id,
    tool: "Bash",
    inputPreview: "npm test",
    suggestions: suggestions.map((label) => ({ label })),
  });

describe("applyDecisionEvent", () => {
  it("adds a held request once and drops it when resolved", () => {
    let pending: readonly PhoneDecision[] = [];
    pending = applyDecisionEvent(pending, request("d-1", 3, ["Always"]));
    const again = applyDecisionEvent(pending, request("d-1", 3));
    expect(again).toBe(pending);
    expect(pending).toEqual([
      {
        id: "d-1",
        leaf: 3,
        agent: "claude",
        tool: "Bash",
        preview: "npm test",
        suggestions: ["Always"],
        at: 5,
      },
    ]);
    pending = applyDecisionEvent(
      pending,
      event("permission-resolved", 3, {
        requestId: "d-1",
        tool: "Bash",
        inputPreview: "",
        outcome: "allow",
      }),
    );
    expect(pending).toEqual([]);
  });

  it("ignores requests nobody holds (no request id)", () => {
    const pending = applyDecisionEvent(
      [],
      event("permission-request", 3, { tool: "Bash", inputPreview: "ls" }),
    );
    expect(pending).toEqual([]);
  });

  it("clears a pane when its agent moves on, leaving other panes", () => {
    let pending: readonly PhoneDecision[] = [];
    pending = applyDecisionEvent(pending, request("a", 3));
    pending = applyDecisionEvent(pending, request("b", 4));
    pending = applyDecisionEvent(pending, event("stop", 3));
    expect(pending.map((item) => item.id)).toEqual(["b"]);
    expect(applyDecisionEvent(pending, event("tool-start", 4))).toBe(pending);
  });

  it("keeps a bounded number of requests", () => {
    let pending: readonly PhoneDecision[] = [];
    for (let i = 0; i < 40; i += 1) {
      pending = applyDecisionEvent(pending, request(`d-${i}`, i));
    }
    expect(pending).toHaveLength(32);
    expect(pending[0].id).toBe("d-8");
  });
});

describe("parseDecide", () => {
  const pending = [
    applyDecisionEvent([], request("d-1", 3, ["Always", "Mode"]))[0],
  ];
  const leaves = new Set([3]);

  it("accepts allow, allow with a suggestion, and deny", () => {
    expect(
      parseDecide(
        { leaf: 3, request: "d-1", behavior: "allow" },
        pending,
        leaves,
      ),
    ).toEqual({ id: "d-1", answer: { behavior: "allow" } });
    expect(
      parseDecide(
        { leaf: 3, request: "d-1", behavior: "allow", remember: 1 },
        pending,
        leaves,
      ).answer,
    ).toEqual({ behavior: "allow", remember: 1 });
    expect(
      parseDecide(
        { leaf: 3, request: "d-1", behavior: "deny" },
        pending,
        leaves,
      ).answer,
    ).toEqual({ behavior: "deny" });
  });

  it("refuses requests of other or hidden terminals, unknown answers and suggestions", () => {
    const bad = [
      null,
      { leaf: 4, request: "d-1", behavior: "allow" },
      { leaf: 3, request: "d-2", behavior: "allow" },
      { leaf: 3, request: "d-1", behavior: "ask" },
      { leaf: 3, request: "d-1", behavior: "allow", remember: 2 },
      { leaf: 3, request: "d-1", behavior: "allow", remember: -1 },
      { leaf: 3, request: "d-1", behavior: "allow", remember: "0" },
    ];
    for (const params of bad) {
      expect(() => parseDecide(params, pending, leaves)).toThrow();
    }
    expect(() =>
      parseDecide(
        { leaf: 3, request: "d-1", behavior: "allow" },
        pending,
        new Set(),
      ),
    ).toThrow();
  });
});

describe("helpers", () => {
  it("shows only listed terminals and summarizes for a notification", () => {
    const pending = [
      ...applyDecisionEvent([], request("a", 3)),
      ...applyDecisionEvent([], request("b", 9)),
    ];
    expect(visibleDecisions(pending, new Set([3])).map((d) => d.id)).toEqual([
      "a",
    ]);
    expect(latestDecision(pending, 9)?.id).toBe("b");
    expect(latestDecision(pending, 1)).toBeNull();
    expect(decisionSummary({ ...pending[0], preview: "npm\n  test" })).toBe(
      "Bash: npm test",
    );
    expect(decisionSummary({ ...pending[0], preview: "" })).toBe("Bash");
  });
});
