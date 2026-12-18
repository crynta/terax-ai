import { describe, expect, it } from "vitest";
import {
  advanceTimeline,
  buildDash,
  EMPTY_TIMELINE,
  ENDED_KEEP_MS,
  MAX_ENDED,
  type PaneLabel,
  startTimeline,
  type Timeline,
  type TrackedSession,
} from "./dash";
import type { MobileTerminal } from "./protocol";

function session(
  status: TrackedSession["status"],
  extra: Partial<TrackedSession> = {},
): TrackedSession {
  return {
    agent: "claude",
    status,
    startedAt: 100,
    lastActivityAt: 100,
    attentionSince: null,
    ...extra,
  };
}

const label =
  (title: string, extra: Partial<PaneLabel> = {}) =>
  () => ({
    title,
    space: "Work",
    open: true,
    private: false,
    ...extra,
  });
const never = () => false;

describe("startTimeline", () => {
  it("counts running turns from when each agent entered its state, not from its launch", () => {
    const t = startTimeline(
      {
        1: session("working", { startedAt: 100, lastActivityAt: 5_000 }),
        2: session("waiting", {
          startedAt: 100,
          lastActivityAt: 7_000,
          attentionSince: 6_000,
        }),
        3: session("waiting", { startedAt: 100, lastActivityAt: 8_000 }),
        4: session("working", { startedAt: 100, lastActivityAt: 99_999 }),
        5: session("working", { startedAt: 100, lastActivityAt: Number.NaN }),
      },
      10_000,
    );
    expect([...t.turns]).toEqual([
      [1, 5_000],
      [2, 6_000],
      [3, 8_000],
      [4, 10_000],
      [5, 10_000],
    ]);
    expect(t.waited.size).toBe(0);
    expect(t.ended).toEqual([]);
  });
});

describe("advanceTimeline", () => {
  it("starts a turn when an agent appears and again when it works after finishing", () => {
    let t = advanceTimeline(
      EMPTY_TIMELINE,
      {},
      { 1: session("working") },
      200,
      never,
      label("a"),
    );
    expect(t.turns.get(1)).toBe(100);
    t = advanceTimeline(
      t,
      { 1: session("working") },
      { 1: session("waiting") },
      300,
      never,
      label("a"),
    );
    expect(t.turns.get(1)).toBe(100);
    t = advanceTimeline(
      t,
      { 1: session("waiting") },
      { 1: session("working") },
      400,
      never,
      label("a"),
    );
    expect(t.turns.get(1)).toBe(400);
  });

  it("keeps the turn across a question the agent asked", () => {
    const t0 = advanceTimeline(
      EMPTY_TIMELINE,
      {},
      { 1: session("waiting") },
      200,
      never,
      label("a"),
    );
    const t = advanceTimeline(
      t0,
      { 1: session("waiting") },
      { 1: session("working") },
      500,
      () => true,
      label("a"),
    );
    expect(t.turns.get(1)).toBe(100);
  });

  it("adds the time spent answering a question to the turn, and forgets it on a new turn", () => {
    const asking = session("waiting", { attentionSince: 300 });
    let t = advanceTimeline(
      EMPTY_TIMELINE,
      {},
      { 1: session("working") },
      200,
      never,
      label("a"),
    );
    t = advanceTimeline(
      t,
      { 1: asking },
      { 1: session("working") },
      450,
      () => true,
      label("a"),
    );
    expect(t.waited.get(1)).toBe(150);
    t = advanceTimeline(
      t,
      { 1: asking },
      { 1: session("working") },
      500,
      () => true,
      label("a"),
    );
    expect(t.waited.get(1)).toBe(350);
    expect(t.turns.get(1)).toBe(100);
    t = advanceTimeline(
      t,
      { 1: session("waiting") },
      { 1: session("working") },
      900,
      never,
      label("a"),
    );
    expect(t.turns.get(1)).toBe(900);
    expect(t.waited.has(1)).toBe(false);
  });

  it("returns the same timeline when nothing it tracks changed", () => {
    const t0 = advanceTimeline(
      EMPTY_TIMELINE,
      {},
      { 1: session("working") },
      200,
      never,
      label("a"),
    );
    const same = advanceTimeline(
      t0,
      { 1: session("working") },
      { 1: session("working", { lastActivityAt: 250 }) },
      300,
      never,
      label("a"),
    );
    expect(same).toBe(t0);
  });

  it("remembers agents that ended, newest first, but never from a private tab", () => {
    let t: Timeline = EMPTY_TIMELINE;
    t = advanceTimeline(
      t,
      {},
      { 1: session("working"), 2: session("working") },
      150,
      never,
      label("x"),
    );
    t = advanceTimeline(
      t,
      { 1: session("working"), 2: session("working") },
      { 2: session("working") },
      900,
      never,
      label("build", { open: false }),
    );
    expect(t.turns.has(1)).toBe(false);
    expect(t.ended).toEqual([
      {
        id: "e1",
        leaf: 1,
        agent: "claude",
        title: "build",
        space: "Work",
        startedAt: 100,
        endedAt: 900,
        closed: true,
      },
    ]);
    const secret = advanceTimeline(
      t,
      { 2: session("working") },
      {},
      950,
      never,
      label("secret", { private: true }),
    );
    expect(secret.ended).toHaveLength(1);
    expect(secret.turns.has(2)).toBe(false);
  });

  it("keeps at most a dozen ended agents", () => {
    let t: Timeline = EMPTY_TIMELINE;
    for (let leaf = 1; leaf <= MAX_ENDED + 3; leaf += 1) {
      t = advanceTimeline(
        t,
        { [leaf]: session("working") },
        {},
        leaf,
        never,
        label(`t${leaf}`),
      );
    }
    expect(t.ended).toHaveLength(MAX_ENDED);
    expect(t.ended[0].leaf).toBe(MAX_ENDED + 3);
  });
});

function listed(
  leaf: number,
  status: MobileTerminal["agentStatus"],
): MobileTerminal {
  return {
    leaf,
    tab: leaf,
    spaceId: "s",
    space: "Work",
    cold: false,
    title: `t${leaf}`,
    active: false,
    agent: status ? "Claude" : null,
    agentKey: status ? "claude" : null,
    agentStatus: status,
  };
}

describe("buildDash", () => {
  const key = (agent: string) => agent;
  const name = (agent: string) => agent.toUpperCase();

  it("describes each listed agent with its times, brief and menu screen", () => {
    const sessions = {
      1: session("working", { lastActivityAt: 500 }),
      2: session("waiting", { lastActivityAt: 600, attentionSince: 650 }),
      3: session("waiting", { lastActivityAt: 700 }),
    };
    const timeline: Timeline = {
      turns: new Map([
        [1, 400],
        [2, 300],
        [3, 350],
      ]),
      waited: new Map([[2, 40]]),
      ended: [],
      seq: 0,
    };
    const dash = buildDash(
      [
        listed(1, "working"),
        listed(2, "waiting"),
        listed(3, "done"),
        listed(4, null),
      ],
      sessions,
      timeline,
      new Map([
        [
          1,
          {
            files: 2,
            activity: "Edit a.rs",
            last: "  ok  ",
            subagents: 2,
            subagentNames: ["Explore", "Review"],
            backgroundAgents: 1,
            backgroundAgentNames: ["Fixer"],
            shells: 0,
            shellList: [],
          },
        ],
        [
          3,
          {
            files: 1,
            activity: null,
            last: null,
            subagents: 4,
            subagentNames: ["stale"],
            backgroundAgents: 1,
            backgroundAgentNames: ["Phone check"],
            shells: 1,
            shellList: [{ description: "Dev server", command: "pnpm dev" }],
          },
        ],
      ]),
      new Map([
        [2, "1. Yes\n2. No"],
        [3, "stale"],
      ]),
      1000,
      key,
      name,
    );
    expect(dash.agents).toEqual([
      {
        leaf: 1,
        since: 500,
        turnStart: 400,
        waited: 0,
        files: 2,
        activity: "Edit a.rs",
        last: "ok",
        // The turn's own sub-agents and the one running in the background.
        subagents: 3,
        subagentNames: ["Explore", "Review", "Fixer"],
        shells: 0,
        shellList: [],
        prompt: null,
      },
      {
        leaf: 2,
        since: 650,
        turnStart: 300,
        waited: 40,
        files: null,
        activity: null,
        last: null,
        subagents: 0,
        subagentNames: [],
        shells: 0,
        shellList: [],
        prompt: "1. Yes\n2. No",
      },
      {
        leaf: 3,
        since: 700,
        turnStart: 350,
        waited: 0,
        files: 1,
        activity: null,
        last: null,
        // A finished turn drops its own subagents but keeps the background ones and the shells
        // it left running.
        subagents: 1,
        subagentNames: ["Phone check"],
        shells: 1,
        shellList: [{ description: "Dev server", command: "pnpm dev" }],
        prompt: null,
      },
    ]);
  });

  it("lists recent ends that are not running again, closed when their pane is gone", () => {
    const now = ENDED_KEEP_MS + 10_000;
    const ended = [
      {
        id: "e3",
        leaf: 1,
        agent: "codex",
        title: "a",
        space: "W",
        startedAt: 0,
        endedAt: now - 100,
        closed: false,
      },
      {
        id: "e2",
        leaf: 9,
        agent: "codex",
        title: "b",
        space: "W",
        startedAt: 0,
        endedAt: now - 200,
        closed: false,
      },
      {
        id: "e1",
        leaf: 8,
        agent: "codex",
        title: "c",
        space: "W",
        startedAt: 0,
        endedAt: 1,
        closed: false,
      },
    ];
    const dash = buildDash(
      [listed(1, "working")],
      { 1: session("working") },
      { turns: new Map(), waited: new Map(), ended, seq: 3 },
      new Map(),
      new Map(),
      now,
      key,
      name,
    );
    expect(dash.ended).toEqual([
      {
        id: "e2",
        leaf: 9,
        agent: "CODEX",
        agentKey: "codex",
        title: "b",
        space: "W",
        startedAt: 0,
        endedAt: now - 200,
        closed: true,
      },
    ]);
  });

  it("clips long messages", () => {
    const dash = buildDash(
      [listed(1, "working")],
      { 1: session("working") },
      EMPTY_TIMELINE,
      new Map([
        [
          1,
          {
            files: 0,
            activity: null,
            last: "x".repeat(400),
            subagents: 0,
            subagentNames: [],
            backgroundAgents: 0,
            backgroundAgentNames: [],
            shells: 0,
            shellList: [],
          },
        ],
      ]),
      new Map(),
      0,
      key,
      name,
    );
    expect(dash.agents[0].last).toHaveLength(280);
    expect(dash.agents[0].turnStart).toBe(100);
  });
});
