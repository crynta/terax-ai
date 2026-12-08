import {
  type AgentHookEvent,
  type AgentRegistry,
  emptyRegistry,
  reduceAgents,
} from "@/modules/agents/model";
import { describe, expect, it } from "vitest";
import { agentsByLeaf } from "../registryStore";
import {
  agentRowState,
  agentShownState,
  buildAgentRows,
  countAttention,
  groupAgentRows,
  type ListAgent,
  type ListTab,
  PINNED_GROUP_ID,
  shortAge,
  stepAgent,
} from "./agentList";

function agent(
  state: ListAgent["state"],
  at = 100,
  waitingReason: ListAgent["waitingReason"] = null,
): ListAgent {
  return {
    agent: "claude",
    state,
    waitingReason,
    startedAt: 0,
    stateSince: at,
    attentionSince: state === "needs-input" ? at - 10 : null,
  };
}

const tabs: ListTab[] = [
  { id: 1, spaceId: "b", title: "api", leaves: [10], activeLeafId: 10 },
  { id: 2, spaceId: "a", title: "web", leaves: [20, 21], activeLeafId: 21 },
  { id: 3, spaceId: "a", title: "docs", leaves: [30], activeLeafId: 30 },
];
const spaces = [
  { id: "a", name: "Alpha" },
  { id: "b", name: "Beta" },
];

describe("agentRowState", () => {
  it.each([
    ["starting", null, "idle"],
    ["idle", null, "idle"],
    ["working", null, "working"],
    ["needs-approval", "permission", "needs-you"],
    ["needs-input", "input", "needs-you"],
    ["needs-input", "idle", "idle"],
    ["error", "error", "needs-you"],
    ["done", null, "done"],
    ["exited", null, null],
  ] as const)("shows %s (%s) as %s", (state, reason, expected) => {
    expect(agentRowState(state, reason)).toBe(expected);
  });
});

describe("a Claude Code session, from hooks to rows", () => {
  const PTY = 7;
  const LEAF = 10;
  let at = 1000;
  const hook = (
    kind: AgentHookEvent["kind"],
    extra: Partial<AgentHookEvent> = {},
  ) =>
    ({
      type: "hook",
      event: {
        paneId: LEAF,
        ptyId: PTY,
        agent: "claude",
        kind,
        at: ++at,
        ...extra,
      },
    }) as const;
  const stateOf = (registry: AgentRegistry) =>
    buildAgentRows({
      agents: agentsByLeaf(registry, (ptyId) => (ptyId === PTY ? LEAF : null)),
      tabs,
      spaces,
      activeTabId: 0,
      local: null,
    })[0]?.state;

  it("is idle until the first prompt, then follows the turn", () => {
    let registry = reduceAgents(emptyRegistry, {
      type: "signal",
      signal: { id: PTY, kind: "started", agent: "claude" },
      at: ++at,
    });
    expect(stateOf(registry)).toBe("idle");
    registry = reduceAgents(registry, hook("session-start"));
    expect(stateOf(registry)).toBe("idle");
    registry = reduceAgents(registry, hook("prompt"));
    expect(stateOf(registry)).toBe("working");

    const permission = { requestId: "r1", tool: "Bash", inputPreview: "ls" };
    registry = reduceAgents(
      registry,
      hook("permission-request", { permission }),
    );
    expect(stateOf(registry)).toBe("needs-you");
    registry = reduceAgents(
      registry,
      hook("permission-resolved", {
        permission: { ...permission, outcome: "allow" },
      }),
    );
    expect(stateOf(registry)).toBe("working");

    registry = reduceAgents(registry, hook("stop"));
    expect(stateOf(registry)).toBe("done");
    registry = reduceAgents(registry, {
      type: "acknowledge",
      ptyId: PTY,
      at: ++at,
    });
    expect(stateOf(registry)).toBe("idle");
    registry = reduceAgents(
      registry,
      hook("notification", { notificationType: "idle_prompt" }),
    );
    expect(stateOf(registry)).toBe("idle");

    registry = reduceAgents(registry, {
      type: "signal",
      signal: { id: PTY, kind: "exited" },
      at: ++at,
    });
    expect(stateOf(registry)).toBeUndefined();
  });

  it("leaves out an agent whose terminal has no pane", () => {
    const registry = reduceAgents(emptyRegistry, hook("prompt"));
    expect(agentsByLeaf(registry, () => null)).toEqual({});
  });
});

describe("buildAgentRows", () => {
  const agents = {
    10: agent("working", 50),
    21: agent("needs-input", 70, "input"),
    30: agent("done", 90),
    99: agent("working"),
  };
  const rows = buildAgentRows({
    agents,
    tabs,
    spaces,
    activeTabId: 2,
    local: null,
  });

  it("orders by space, then tab, and skips agents without a tab", () => {
    expect(rows.map((row) => row.key)).toEqual([
      "leaf-21",
      "leaf-30",
      "leaf-10",
    ]);
  });

  it("numbers panes of a split tab and names the space", () => {
    expect(rows[0]).toMatchObject({
      title: "web 2",
      spaceName: "Alpha",
      state: "needs-you",
      since: 60,
      current: true,
      target: { tabId: 2, leafId: 21 },
    });
    expect(rows[1]).toMatchObject({ title: "docs", state: "done", since: 90 });
    expect(rows[2]).toMatchObject({ spaceName: "Beta", current: false });
  });

  it("puts the Terax agent first without a pane target", () => {
    const withLocal = buildAgentRows({
      agents,
      tabs,
      spaces,
      activeTabId: 2,
      local: { agent: "terax", status: "waiting" },
    });
    expect(withLocal[0]).toMatchObject({
      key: "local",
      target: null,
      state: "needs-you",
    });
  });

  it("groups by urgency with the newest change first", () => {
    const more = buildAgentRows({
      agents: { ...agents, 20: agent("needs-input", 80, "input") },
      tabs,
      spaces,
      activeTabId: 2,
      local: null,
    });
    const groups = groupAgentRows(more, "priority");
    expect(groups.map((group) => group.id)).toEqual([
      "needs-you",
      "done",
      "working",
    ]);
    expect(groups[0].rows.map((row) => row.key)).toEqual([
      "leaf-20",
      "leaf-21",
    ]);
  });

  it("groups by space and reports each group's most urgent state", () => {
    const groups = groupAgentRows(rows, "space");
    expect(groups.map((group) => [group.label, group.state])).toEqual([
      ["Alpha", "needs-you"],
      ["Beta", "working"],
    ]);
  });

  it("counts agents that need an answer and agents that finished unseen", () => {
    expect(countAttention(Object.values(agents))).toEqual({
      needsYou: 1,
      done: 1,
    });
    expect(countAttention([agent("idle"), agent("starting")])).toEqual({
      needsYou: 0,
      done: 0,
    });
  });
});

describe("shortAge", () => {
  it.each([
    [0, "now"],
    [59_000, "now"],
    [60_000, "1m"],
    [59 * 60_000, "59m"],
    [60 * 60_000, "1h"],
    [47 * 3_600_000, "1d"],
    [72 * 3_600_000, "3d"],
  ])("formats %d ms as %s", (ms, expected) => {
    expect(shortAge(ms)).toBe(expected);
  });
});

describe("pins, unread marks and sub-agents", () => {
  const agents = {
    10: agent("working", 300),
    20: agent("idle", 200),
    21: agent("done", 250),
    30: agent("needs-approval", 100),
  };

  it("puts pinned rows first, in pin order, and keeps them out of the rest", () => {
    const rows = buildAgentRows({
      agents,
      tabs,
      spaces,
      activeTabId: 1,
      local: null,
      marks: { pinned: { 20: 2, 10: 1 }, unread: {} },
    });
    const groups = groupAgentRows(rows, "priority");
    expect(groups[0].id).toBe(PINNED_GROUP_ID);
    expect(groups[0].rows.map((row) => row.key)).toEqual([
      "leaf-10",
      "leaf-20",
    ]);
    expect(groups[0].state).toBe("working");
    const rest = groups.slice(1).flatMap((group) => group.rows);
    expect(rest.map((row) => row.key).sort()).toEqual(["leaf-21", "leaf-30"]);
  });

  it("shows a seen turn marked unread as done, from the time it was marked", () => {
    const rows = buildAgentRows({
      agents,
      tabs,
      spaces,
      activeTabId: 1,
      local: null,
      marks: { pinned: {}, unread: { 20: 900, 10: 900 } },
    });
    const web = rows.find((row) => row.key === "leaf-20");
    expect(web).toMatchObject({ state: "done", unread: true, since: 900 });
    // A mark on a working agent changes nothing.
    expect(rows.find((row) => row.key === "leaf-10")).toMatchObject({
      state: "working",
      unread: false,
    });
    expect(
      countAttention([
        { state: "idle", waitingReason: null, unread: true },
        { state: "working", waitingReason: null, unread: true },
      ]),
    ).toEqual({ needsYou: 0, done: 1 });
  });

  it("lists running sub-agents, oldest first, also after the parent's turn ended", () => {
    const subagents = {
      b: { id: "b", type: "reviewer", state: "running", startedAt: 20 },
      a: { id: "a", type: "Explore", state: "running", startedAt: 10 },
      c: { id: "c", type: "done-one", state: "done", startedAt: 5 },
    };
    const rows = buildAgentRows({
      agents: {
        10: { ...agent("working"), subagents },
        30: { ...agent("done"), subagents },
      },
      tabs,
      spaces,
      activeTabId: 1,
      local: null,
    });
    expect(rows.find((row) => row.key === "leaf-10")?.subagents).toEqual([
      { id: "a", type: "Explore", since: 10 },
      { id: "b", type: "reviewer", since: 20 },
    ]);
    expect(
      rows.find((row) => row.key === "leaf-30")?.subagents.map((s) => s.id),
    ).toEqual(["a", "b"]);
  });

  it("steps through agents in list order, wrapping, from the current pane", () => {
    const rows = buildAgentRows({
      agents,
      tabs,
      spaces,
      activeTabId: 2,
      local: { agent: "terax", status: "working" },
    });
    const groups = groupAgentRows(rows, "priority");
    // Order: needs you (docs), done (web 2), working (api), idle (web 1); current is web 2.
    expect(stepAgent(groups, 1)).toEqual({ tabId: 1, leafId: 10 });
    expect(stepAgent(groups, -1)).toEqual({ tabId: 3, leafId: 30 });
    const none = buildAgentRows({
      agents,
      tabs,
      spaces,
      activeTabId: 99,
      local: null,
    });
    const order = groupAgentRows(none, "priority");
    expect(stepAgent(order, 1)).toEqual({ tabId: 3, leafId: 30 });
    expect(stepAgent(order, -1)).toEqual({ tabId: 2, leafId: 20 });
    expect(stepAgent([], 1)).toBeNull();
  });
});

describe("agentShownState", () => {
  const running = {
    a: { id: "a", type: "Explore", state: "running", startedAt: 1 },
  };
  const finished = {
    a: { id: "a", type: "Explore", state: "done", startedAt: 1 },
  };

  it("shows a done or idle agent as working while a sub-agent runs", () => {
    expect(agentShownState({ ...agent("done"), subagents: running })).toBe(
      "working",
    );
    expect(agentShownState({ ...agent("idle"), subagents: running })).toBe(
      "working",
    );
    expect(agentShownState({ ...agent("done"), subagents: finished })).toBe(
      "done",
    );
  });

  it("keeps a question or an exit as it is", () => {
    expect(
      agentShownState({ ...agent("needs-approval"), subagents: running }),
    ).toBe("needs-you");
    expect(agentShownState({ ...agent("exited"), subagents: running })).toBe(
      null,
    );
  });
});
