import type {
  AgentEntity_Serialize,
  OrchAgent_Serialize,
  Tab_Serialize,
} from "@/core/commands";
import {
  arrange,
  describe as describeAgent,
  doing,
  elapsed,
  positions,
  projectAt,
  type Sources,
} from "@/features/agents/lib/agentList";
import { isCut } from "@/features/agents/lib/format";
import {
  board,
  currentContext,
  search,
  stateOf,
  visibleProjects,
} from "@/features/agents/lib/projects";
import { describe, expect, it } from "vitest";

let started = 0;
const agent = (id: string, patch: Partial<OrchAgent_Serialize> = {}) =>
  ({
    id,
    kind: "codex",
    name: id,
    model: null,
    effort: null,
    parent: null,
    projectRoot: "/work/app",
    cwd: "/work/app",
    surface: { kind: "headless" },
    phase: "working",
    observed: { kind: "live" },
    startedAt: ++started,
    phaseSince: 1,
    lastResult: null,
    error: null,
    ...patch,
  }) as OrchAgent_Serialize;

const result = {
  turn: 1,
  status: "completed",
  preview: "All good",
  truncated: false,
  at: 1,
} as OrchAgent_Serialize["lastResult"];
const finished = { phase: "idle" as const, lastResult: result };
const stale = { kind: "stale", since: 1, reason: "offline" } as never;

const terminal = (ptyId: number, session = {}, entity = {}) =>
  ({
    ptyId,
    tabId: ptyId,
    leafId: ptyId,
    activity: "working",
    ...entity,
    session: {
      ptyId,
      agent: "claude",
      state: "working",
      waitingReason: null,
      cwd: `/work/pty${ptyId}`,
      lastPrompt: null,
      lastMessage: null,
      currentTool: null,
      startedAt: ++started,
      stateSince: 1,
      subagents: {},
      pendingPermissions: [],
      ...session,
    },
  }) as unknown as AgentEntity_Serialize;

const from = (
  agents: OrchAgent_Serialize[],
  terminals: Sources["terminals"] = {},
  rest: Partial<Sources> = {},
): Sources => ({
  agents: Object.fromEntries(agents.map((item) => [item.id, item])),
  terminals,
  ...rest,
});
const keys = (nodes: ReturnType<typeof arrange>) => nodes.map(({ key }) => key);

it("settles a project's failure only when a later worker succeeded", () => {
  const failed = agent("try", {
    parent: "lead",
    phase: "failed",
    startedAt: 10,
    phaseSince: 20,
  });
  const mark = (patch: Partial<OrchAgent_Serialize>) => {
    const other = agent("other", { parent: "lead", ...finished, ...patch });
    const all = from([agent("lead", { phase: "idle" }), failed, other]);
    return stateOf(board(arrange(all), all)[0], all).mark;
  };
  expect(mark({ startedAt: 21 })).toBe("");
  // After a restart its status is unknown, but the saved result still counts.
  expect(mark({ startedAt: 21, observed: stale })).toBe("");
  expect(mark({ startedAt: 11 })).toBe("failed");
  expect(mark({ startedAt: 21, lastResult: null })).toBe("failed");
  expect(
    mark({
      startedAt: 21,
      lastResult: { ...result, status: "failed" } as never,
    }),
  ).toBe("failed");
});

it("keeps a project's failure when something unrelated succeeded", () => {
  const failed = agent("try", { parent: "gone", phase: "failed" });
  for (const parent of [null, "elsewhere"]) {
    const other = agent("other", { parent, ...finished, startedAt: 99 });
    const all = from([failed, other]);
    expect(stateOf(board(arrange(all), all)[0], all).mark).toBe("failed");
  }
});

describe("one conversation is one row", () => {
  const native = (sessionId: string) =>
    ({ kind: "claude", sessionId, shortId: null }) as never;
  const ended = { phase: "stopped" as const, native: native("s") };
  const kid = agent("kid", { parent: "old", ...finished });
  const saved = (id: string, patch = {}) =>
    ({
      key: `claude:${id}`,
      provider: "claude",
      sessionId: id,
      name: "Same title",
      projectRoot: "/work/app",
      presence: "saved",
      place: "unknown",
      ...patch,
    }) as never;

  it("moves the workers of an ended lead to the tab that resumed it", () => {
    const tab = terminal(5, { sessionId: "s" });
    const [row, ...rest] = arrange(
      from([agent("old", ended), kid], { 5: tab }),
    );
    expect(rest).toEqual([]);
    expect([row.key, keys(row.kids)]).toEqual(["5", ["kid"]]);
  });

  it("moves them to the newest record, and to the row that stands for a copy", () => {
    const old = agent("old", ended);
    const next = agent("next", ended);
    const [row, ...rest] = arrange(from([old, next, kid]));
    expect([rest, row.key, keys(row.kids)]).toEqual([[], "next", ["kid"]]);

    const found = { "claude:b": saved("b", { joined: ["claude:s"] }) };
    const nodes = arrange(from([agent("old", ended), kid], {}, { found }));
    expect(keys(nodes)).toEqual(["claude:b"]);
    expect(keys(nodes[0].kids)).toEqual(["kid"]);
  });

  it("keeps the workers with their lead while a pointer holds the list", () => {
    const all = from([agent("old", ended), kid], {
      5: terminal(5, { sessionId: "s" }),
    });
    const before = arrange(all);
    const after = arrange(all, positions(before), () => false, true);
    expect(after).toEqual(before);
  });

  it("never joins by title, provider or a missing id, or while both run", () => {
    const count = (
      old: Partial<OrchAgent_Serialize>,
      session: object,
      title = "Same title",
    ) =>
      arrange(from([agent("old", old)], { 5: terminal(5, session, { title }) }))
        .length;
    const named = { ...ended, name: "Same title" };
    expect(count(named, { sessionId: "other" })).toBe(2);
    expect(count(named, { sessionId: "s", agent: "codex" })).toBe(2);
    expect(count({ ...named, native: null }, {})).toBe(2);
    expect(count({ native: native("s") }, { sessionId: "s" })).toBe(2);
  });
});

describe("order", () => {
  it("lists sessions newest first and never by state", () => {
    const old = agent("old");
    const pty = terminal(5);
    const young = agent("young");
    const order = ["young", "5", "old"];
    expect(keys(arrange(from([old, young], { 5: pty })))).toEqual(order);
    const asking = { ...old, phase: "needsApproval" as const };
    const done = { ...young, ...finished };
    expect(keys(arrange(from([asking, done], { 5: pty })))).toEqual(order);
  });

  it("keeps the agents of a lead in the order they started", () => {
    const lead = agent("lead");
    const one = agent("one", { parent: "lead" });
    const two = agent("two", { parent: "lead", phase: "needsInput" });
    expect(keys(arrange(from([lead, two, one]))[0].kids)).toEqual([
      "one",
      "two",
    ]);
  });

  it("holds rows in place, adds new rows last and folds by state alone", () => {
    const lead = agent("lead");
    const worker = agent("w", { parent: "lead" });
    const held = positions(arrange(from([lead, worker])));
    const after = from([lead, { ...worker, ...finished }, agent("late")]);
    const still = arrange(after, held);
    expect(keys(still)).toEqual(["lead", "late"]);
    expect(still[0].kids[0].folded).toBe(true);
    const settled = arrange(after);
    expect(keys(settled)).toEqual(["late", "lead"]);
    expect(settled[1].kids[0].folded).toBe(true);
  });
});

it("folds a failed worker only after it was looked at", () => {
  const all = from([
    agent("lead"),
    agent("bad", { parent: "lead", phase: "failed" }),
  ]);
  expect(arrange(all)[0].kids[0].folded).toBe(false);
  expect(arrange(all, undefined, () => true)[0].kids[0].folded).toBe(true);
});

describe("both sources", () => {
  const pane = { kind: "pane", ptyId: 7, tabId: 7, leafId: 7 } as never;

  it("shows an agent once when its live pane is also a terminal agent", () => {
    const terminals = { 7: terminal(7), 8: terminal(8) };
    const all = from([agent("x", { surface: pane })], terminals);
    expect(keys(arrange(all))).toEqual(["x", "8"]);
  });

  it.each([{ observed: stale }, { phase: "stopped" as const }])(
    "does not let an old record claim a reused pane: %o",
    (patch) => {
      const all = from([agent("x", { surface: pane, ...patch })], {
        7: terminal(7),
      });
      expect(keys(arrange(all)).sort()).toEqual(["7", "x"]);
    },
  );

  it("goes back to one row when contact returns", () => {
    const terminals = { 7: terminal(7) };
    const rows = (patch = {}) =>
      keys(arrange(from([agent("x", { surface: pane, ...patch })], terminals)));
    expect(rows()).toEqual(["x"]);
    expect(rows({ observed: stale })).toHaveLength(2);
    expect(rows()).toEqual(["x"]);
  });

  it("puts sub-agents of a terminal under the row that owns it", () => {
    const subagents = {
      s: { id: "s", type: "Explore", state: "running", startedAt: 1 },
    };
    const terminals = { 7: terminal(7, { subagents }) };
    expect(keys(arrange(from([], terminals))[0].kids)).toEqual(["7/s"]);
    const owned = arrange(from([agent("x", { surface: pane })], terminals));
    expect(keys(owned)).toEqual(["x"]);
    expect(keys(owned[0].kids)).toEqual(["7/s"]);
  });

  it("keeps a named background helper under a finished session", () => {
    const subagents = {
      a: { type: "general-purpose", name: "Count files", state: "running" },
      b: { type: "general-purpose", state: "running" },
      c: { type: "Explore", state: "running" },
    };
    const all = from([], { 7: terminal(7, { state: "done", subagents }) });
    expect(keys(arrange(all)[0].kids).sort()).toEqual(["7/a", "7/b", "7/c"]);
    expect(describeAgent("7/a", all)).toMatchObject({
      name: "Count files",
      state: "working",
    });
    expect(describeAgent("7/b", all)?.name).toBe("Helper");
    expect(describeAgent("7/c", all)?.name).toBe("Explore");
  });

  it("says what an agent in a pane does right now", () => {
    const currentTool = { name: "Bash", inputPreview: "pnpm test" };
    const all = from([agent("x", { surface: pane })], {
      7: terminal(7, { currentTool }),
    });
    expect(describeAgent("x", all)?.news).toBe("Running pnpm test");
  });
});

it("keeps a worker visible when its lead is gone", () => {
  expect(keys(arrange(from([agent("w", { parent: "gone" })])))).toEqual(["w"]);
});

it.each([
  ["Trust needed", false, "Trust needed"],
  ["Other detail", false, "Trust needed\n\nOther detail"],
  ["Trust needed", true, "Trust needed\n\nTrust needed…"],
  ["Trust needed ", false, "Trust needed\n\nTrust needed "],
])(
  "deduplicates only exact failure text (%s, truncated %s)",
  (preview, truncated, expected) => {
    const task = agent("failed", {
      phase: "failed",
      error: { code: "trust_required", message: "Trust needed", detail: null },
      lastResult: { turn: 1, status: "failed", at: 2, preview, truncated },
    });
    expect(describeAgent("failed", from([task]))?.result).toBe(expected);
  },
);

describe("names of terminal agents", () => {
  const tab = (patch: object) =>
    [
      { id: 3, kind: "terminal", title: "t", cwd: null, ...patch },
    ] as never as Tab_Serialize[];
  it.each([
    [
      "the name the person gave the tab",
      { title: "Fix login" },
      { customTitle: "Mine" },
      "Mine",
    ],
    ["the session title", { title: "Fix login" }, {}, "Fix login"],
    ["no folder and no prompt", {}, { cwd: "/work/tab" }, "Claude session"],
  ])("uses %s", (_, entity, tabPatch, name) => {
    const terminals = {
      3: terminal(3, { lastPrompt: "Please fix it" }, entity),
    };
    const all = from([], terminals, { tabs: tab(tabPatch) });
    expect(describeAgent("3", all)?.name).toBe(name);
  });
});

describe("marks", () => {
  it.each([
    [{ phase: "working" as const }, "working", null],
    [{ phase: "needsApproval" as const }, "needs", null],
    [finished, "", null],
    [{ observed: stale }, "stale", null],
    [
      { phase: "failed" as const, error: { message: "No port" } as never },
      "failed",
      "No port",
    ],
  ])("shows %o as %j with news %j", (patch, mark, news) => {
    const item = describeAgent("x", from([agent("x", patch)]));
    expect(item?.mark).toBe(mark);
    expect(item?.news ?? null).toBe(news);
  });

  it.each([
    [{ state: "done", lastMessage: "Updated" }, 1, "", null],
    [{ state: "done", lastMessage: "Updated" }, 4, "", null],
    [{ state: "idle", lastMessage: "Updated" }, 1, "", null],
    [{ state: "needs-input", waitingReason: "idle" }, 1, "", null],
    [{ state: "needs-input", waitingReason: "input" }, 1, "needs", null],
    [{ state: "working", lastPrompt: "Fix it" }, 1, "working", null],
  ])("shows terminal %o with tab %i open as %j", (session, tab, mark, news) => {
    const all = from([], { 4: terminal(4, session) }, { activeTabId: tab });
    const item = describeAgent("4", all);
    expect(item?.mark).toBe(mark);
    expect(item?.news ?? null).toBe(news);
  });
});

it("marks a row as new only from an open line", () => {
  const all = from([agent("x", finished)], {
    4: terminal(4, { state: "done" }),
  });
  const fresh = { ...all, fresh: new Set(["x", "4"]) };
  for (const key of ["x", "4"]) {
    expect(describeAgent(key, all)?.mark).toBe("");
    expect(describeAgent(key, fresh)?.mark).toBe("unread");
  }
});

describe("projects", () => {
  const project = (root: string, more = 0, lastActiveAt = 1) => ({
    root,
    name: root,
    icon: null,
    open: false,
    lastActiveAt,
    more,
  });
  const list = (all: Sources, held?: ReturnType<typeof board>) =>
    board(arrange(all), all, held).map(({ name, near, open }) => [
      name,
      near,
      keys(open),
    ]);

  it("counts every checkout to its repository, also without the engine", () => {
    const worktrees = [
      { path: "/work/app", branch: "main", isMain: true },
      { path: "/trees/fix", branch: "fix/login", isMain: false },
    ] as never;
    const all = from(
      [agent("a", { cwd: "/trees/fix" })],
      { 4: terminal(4, { cwd: "/trees/fix/web" }), 5: terminal(5) },
      { worktrees },
    );
    expect(list(all)).toEqual([
      ["app", true, ["4", "a"]],
      ["pty5", true, ["5"]],
    ]);
    expect(describeAgent("4", all)?.where).toBe("fix/login");
  });

  it("never gives a folder above projects what runs inside them", () => {
    const projects = ["/Users/mira", "/Users/mira/app"].map((root) =>
      project(root),
    );
    const all = from([], {}, { projects });
    expect(projectAt("/Users/mira/app/web", all)).toBe("/Users/mira/app");
    expect(projectAt("/Users/mira", all)).toBe("/Users/mira");
    expect(projectAt("/Users/mira/unknown", all)).toBeUndefined();
    expect(projectAt("/Users/mira/apple", all)).toBeUndefined();
  });

  it("follows the tabs, then names, then last use", () => {
    const tabs = [
      { id: 1, kind: "terminal", cwd: "/Users/mira" },
      { id: 2, kind: "terminal", cwd: "/dev/shell/src" },
      { id: 5, kind: "terminal", cwd: "/work/pty5" },
    ] as never;
    const all = from(
      [agent("z", { projectRoot: "/dev/zoo" }), agent("b")],
      { 5: terminal(5) },
      {
        tabs,
        projects: [
          project("/dev/old", 1, 5),
          project("/dev/shell", 1),
          project("/dev/new", 1, 9),
        ],
      },
    );
    const order = ["shell", "pty5", "app", "zoo", "new", "old"];
    expect(list(all).map(([name]) => name)).toEqual(order);
    expect(list(all).map(([, near]) => near)).toEqual(
      [1, 1, 1, 1, 0, 0].map(Boolean),
    );
    const held = board(arrange(all), all);
    expect(list({ ...all, tabs: [] as never }, held).map(([n]) => n)).toEqual(
      order,
    );
  });

  it("tells projects of the same name apart", () => {
    const projects = [project("/a/web", 1), project("/b/web", 1)];
    const names = list(from([], {}, { projects })).map(([name]) => name);
    expect(names).toEqual(["a/web", "b/web"]);
  });
});

it("shortens long paths in titles, where only the end differs", () => {
  const name = (title: string) =>
    describeAgent("4", from([], { 4: terminal(4, {}, { title }) }))?.name;
  expect(name("Your brief is /Users/mira/Dev/app/141-tide.md now")).toBe(
    "Your brief is 141-tide.md now",
  );
  expect(name("See https://example.com/a/b/c/d")).toBe(
    "See https://example.com/a/b/c/d",
  );
  expect(name("Move src/a/b/c/d.ts")).toBe("Move src/a/b/c/d.ts");
});

describe("found sessions", () => {
  const session = (key: string, patch = {}) =>
    ({
      key,
      provider: key.split(":")[0],
      sessionId: key.split(":")[1],
      projectRoot: "/work/app",
      possibleDuplicate: false,
      name: "Found title",
      cwd: "/work/app",
      branch: "main",
      worktree: null,
      model: null,
      effort: null,
      context: null,
      place: "codexApp",
      presence: "idle",
      since: null,
      startedAt: 1,
      lastActiveAt: 1,
      parent: null,
      action: "reveal",
      ...patch,
    }) as never;

  it("keeps today's branch out of saved sessions", () => {
    const worktrees = [{ path: "/work/app", branch: "today", isMain: true }];
    const found = {
      "claude:a": session("claude:a", { presence: "saved", branch: null }),
      "codex:b": session("codex:b", { presence: "saved", branch: "then" }),
      "codex:c": session("codex:c", { branch: null }),
    };
    const all = from([], {}, { found, worktrees });
    expect(describeAgent("claude:a", all)?.where).toBeNull();
    expect(describeAgent("codex:b", all)?.where).toBe("then");
    expect(describeAgent("codex:c", all)?.where).toBe("today");
  });

  it("shows the active tab once when two panes share a server thread", () => {
    const panes = [3, 4].map((ptyId) => ({
      ptyId,
      tabId: ptyId,
      leafId: ptyId,
      key: "codex:x",
      titleMatch: null,
      branch: null,
      projectRoot: "/home/dev/a",
      worktree: null,
      model: null,
      effort: null,
      context: null,
    }));
    const found = { "codex:x": session("codex:x") };
    const all = from(
      [],
      {
        3: terminal(3, { agent: "codex" }),
        4: terminal(4, { agent: "codex" }),
      },
      { found, panes, activeTabId: 4 },
    );
    expect(keys(arrange(all))).toEqual(["4"]);
    expect(describeAgent("4", all)?.project).toBe("/home/dev/a");
    expect(keys(arrange({ ...all, activeTabId: 3 }))).toEqual(["3"]);
  });

  it("uses only the active pane for state and actions on a title match", () => {
    const titleMatch = {
      alsoIn: null,
      key: "codex:thread",
      name: "Read Terax project guidance",
      startedAt: 12,
      lastActiveAt: 36,
    };
    const panes = [3, 4].map((ptyId) => ({
      ptyId,
      tabId: ptyId,
      leafId: ptyId,
      key: null,
      titleMatch,
      branch: "fix/écran",
      projectRoot: "/home/dev/a",
      worktree: null,
      model: null,
      effort: null,
      context: null,
    }));
    const first = terminal(
      3,
      { agent: "codex", state: "working" },
      { title: titleMatch.name },
    );
    const second = terminal(
      4,
      { agent: "codex", state: "needs-input" },
      { title: titleMatch.name },
    );
    const all = from([], { 3: first, 4: second }, { panes, activeTabId: 4 });
    expect(keys(arrange(all))).toEqual(["4"]);
    const item = describeAgent("4", all);
    expect(item).toMatchObject({
      name: titleMatch.name,
      startedAt: 12,
      activeAt: 36,
      where: "fix/écran",
      mark: "needs",
      project: "/home/dev/a",
    });
    expect(item?.action).toBeUndefined();
    expect(keys(arrange({ ...all, activeTabId: 3 }))).toEqual(["3"]);
    const mixed = {
      ...all,
      panes: [
        { ...panes[0], key: "codex:thread", titleMatch: null },
        { ...panes[1], titleMatch: { ...titleMatch, alsoIn: 3 } },
      ],
    };
    expect(keys(arrange(mixed))).toEqual(["4"]);
    expect(keys(arrange({ ...mixed, activeTabId: 3 }))).toEqual(["3"]);
    expect(keys(arrange({ ...mixed, terminals: { 4: second } }))).toEqual([
      "4",
    ]);
    expect(
      arrange({
        ...mixed,
        terminals: {
          3: terminal(3, { agent: "codex", sessionId: "other" }),
          4: second,
        },
      }),
    ).toHaveLength(2);
    for (const changed of [
      terminal(
        4,
        { agent: "codex", sessionId: "different" },
        { title: titleMatch.name },
      ),
      terminal(4, { agent: "codex" }, { title: "Changed" }),
      terminal(4, { agent: "codex" }),
    ]) {
      const updated = { ...all, terminals: { 3: first, 4: changed } };
      expect(arrange(updated)).toHaveLength(2);
      expect(describeAgent("4", updated)?.activeAt).toBe(1);
    }
    const unnamed = {
      ...all,
      terminals: { 4: terminal(4, { agent: "codex" }) },
    };
    expect(describeAgent("4", unnamed)?.name).toBe("New session");
    expect(keys(arrange({ ...all, terminals: { 3: first } }))).toEqual(["3"]);
  });

  it("shows a session once, and Terax wins", () => {
    const found = { "claude:s1": session("claude:s1") };
    const all = from([], { 4: terminal(4, { sessionId: "s1" }) }, { found });
    expect(keys(arrange(all))).toEqual(["4"]);
    expect(describeAgent("4", all)?.name).toBe("Found title");
  });

  it("puts a worker under its lead and saved ones last by last use", () => {
    const saved = { presence: "saved" };
    const found = {
      "codex:old": session("codex:old", { ...saved, lastActiveAt: 5 }),
      "codex:new": session("codex:new", { ...saved, lastActiveAt: 9 }),
      "codex:lead": session("codex:lead"),
      "codex:kid": session("codex:kid", { parent: "lead" }),
    };
    const tree = arrange(from([], {}, { found }));
    expect(keys(tree)).toEqual(["codex:lead", "codex:new", "codex:old"]);
    expect(keys(tree[0].kids)).toEqual(["codex:kid"]);
  });

  describe("a typed Codex lead and its Claude workers", () => {
    const parent = "codex:thread";
    const failed = agent("Rate check", {
      kind: "claude",
      parent,
      phase: "failed",
    });
    const retry = agent("Rate check retry", {
      kind: "claude",
      parent,
      ...finished,
    });
    const lead = terminal(
      3,
      { agent: "codex", cwd: "/work/app" },
      { title: "Harbor" },
    );
    const pane = {
      ptyId: 3,
      tabId: 3,
      leafId: 3,
      key: parent,
      titleMatch: null,
      branch: "main",
      projectRoot: "/work/app",
      worktree: null,
      model: null,
      effort: null,
      context: null,
    };

    it("keeps the active worker beneath the session and alongside the unseen failure", () => {
      const task = {
        ...retry,
        surface: {
          kind: "pane" as const,
          window: "main",
          ptyId: 4,
          tabId: 4,
          leafId: 4,
        },
      };
      for (const activeTabId of [3, 4]) {
        const all = from(
          [task, failed, agent("Other")],
          {
            3: terminal(3, {
              agent: "codex",
              sessionId: "thread",
              cwd: "/work/app",
            }),
            4: terminal(4),
          },
          { activeTabId },
        );
        const tree = arrange(all);
        const context = currentContext(tree, all);
        const projects = visibleProjects(board(tree, all), context).projects;
        expect(context).toMatchObject({
          lead: "3",
          key: activeTabId === 3 ? "3" : task.id,
        });
        expect(keys(projects[0].open)).toEqual(["3", "Other"]);
        expect(projects[0].open[0].kids).toMatchObject([
          { key: failed.id, folded: false },
          { key: retry.id, folded: true },
        ]);
      }
    });

    it("uses a proven pane or a visible provider row, with no duplicate lead", () => {
      const found = { [parent]: session(parent) };
      const all = from([retry, failed], { 3: lead }, { panes: [pane], found });
      expect(arrange(all)).toMatchObject([
        { key: "3", kids: [{ key: failed.id }, { key: retry.id }] },
      ]);
      expect(arrange(from([failed], {}, { found }))).toMatchObject([
        { key: parent, kids: [{ key: failed.id }] },
      ]);
    });

    it("goes under the tab that shows the only thread with its title", () => {
      const task = agent("Code word", { kind: "claude", parent });
      const titled = {
        ...pane,
        key: null,
        titleMatch: {
          alsoIn: null,
          key: parent,
          name: "Harbor",
          startedAt: 1,
          lastActiveAt: 2,
        },
      };
      const show = (title: string) => {
        const tab = terminal(3, { agent: "codex" }, { title });
        const tree = arrange(from([task], { 3: tab }, { panes: [titled] }));
        return tree.map(({ key, kids }) => [key, ...keys(kids)]);
      };
      expect(show("Harbor")).toEqual([["3", task.id]]);
      // The tab moved on to another thread.
      expect(show("Else")).toHaveLength(2);
    });

    it("never takes a worker from its lead because a title looks like an ID", () => {
      const boss = agent("ag_1");
      const task = agent("Rates", { parent: "ag_1" });
      const tab = terminal(3, { agent: "codex" }, { title: "ag_1" });
      const titled = {
        ...pane,
        key: null,
        titleMatch: {
          alsoIn: null,
          key: parent,
          name: "ag_1",
          startedAt: 1,
          lastActiveAt: 2,
        },
      };
      const tree = arrange(from([boss, task], { 3: tab }, { panes: [titled] }));
      const lead = tree.find(({ key }) => key === boss.id);
      expect(lead).toMatchObject({ kids: [{ key: task.id }], live: 2 });
    });

    it("stays with the listed one of two tabs that show its lead's thread", () => {
      const task = agent("Code word", { kind: "claude", parent });
      const titled = {
        ...pane,
        ptyId: 4,
        tabId: 4,
        leafId: 4,
        key: null,
        titleMatch: {
          alsoIn: 3,
          key: parent,
          name: "Harbor",
          startedAt: 1,
          lastActiveAt: 2,
        },
      };
      const terminals = {
        3: terminal(3, { agent: "codex", sessionId: "thread" }),
        4: terminal(4, { agent: "codex" }, { title: "Harbor" }),
      };
      const tree = arrange(
        from([task], terminals, { panes: [pane, titled], activeTabId: 4 }),
      );
      expect(tree.map(({ key, kids }) => [key, ...keys(kids)])).toEqual([
        ["4", task.id],
      ]);
    });

    it("keeps activity under the same thread when a second tab or a linked lead owns it", () => {
      const task = agent("Running", { kind: "claude", parent });
      const terminals = {
        3: lead,
        4: terminal(4, { agent: "codex", sessionId: "thread" }),
      };
      const all = from([task], terminals, { panes: [pane], activeTabId: 4 });
      expect(arrange(all)).toMatchObject([
        { key: "4", kids: [{ key: task.id, folded: false }], live: 1 },
      ]);
      const linked = agent("Linked", {
        native: { kind: "codex", threadId: "thread" },
        surface: {
          kind: "pane",
          window: "main",
          ptyId: 3,
          tabId: 3,
          leafId: 3,
        },
      });
      const after = from([linked, { ...task, parent: linked.id }], terminals, {
        panes: [pane],
      });
      expect(arrange(after)).toMatchObject([
        { key: linked.id, kids: [{ key: task.id }], live: 2 },
      ]);
    });

    it("does not mistake a title, reused pane, other provider or changed thread for the lead", () => {
      for (const [t, p] of [
        [
          lead,
          {
            ...pane,
            key: null,
            titleMatch: {
              name: lead.title,
              alsoIn: null,
              key: "codex:another",
            },
          },
        ],
        [lead, { ...pane, leafId: 9 }],
        [lead, { ...pane, tabId: 9 }],
        [terminal(3), pane],
        [terminal(3, { agent: "codex", sessionId: "other" }), pane],
      ] as const) {
        const all = from([failed], { 3: t }, { panes: [p] as never });
        expect(keys(arrange(all)).sort()).toEqual(["3", failed.id]);
      }
    });

    it("shows a matching completed retry within its family in search", () => {
      const other = agent("Summary", { parent, ...finished });
      const all = from([retry, failed, other], { 3: lead }, { panes: [pane] });
      const { projects } = search(all, ["retry"], 0, 20);
      expect(projects[0].open).toMatchObject([
        {
          key: "3",
          kids: [
            { key: failed.id },
            { key: retry.id, folded: false },
            { key: other.id, folded: true },
          ],
        },
      ]);
    });
  });

  it("claims work only when it was reported", () => {
    for (const [presence, mark] of [
      ["working", "working"],
      ["waiting", "needs"],
      ["open", ""],
      ["idle", ""],
    ]) {
      const found = { "codex:x": session("codex:x", { presence }) };
      expect(describeAgent("codex:x", from([], {}, { found }))?.mark).toBe(
        mark,
      );
    }
  });
});

it.each([
  ["Edit", "/work/app/src/Form.tsx", "Editing Form.tsx"],
  ["apply_patch", "*** Begin Patch\n+ x", "Editing files"],
  ["Read", "C:\\app\\notes.md", "Reading notes.md"],
  ["exec_command", "pnpm test\npnpm lint", "Running pnpm test"],
  ["mcp__github__list_issues", "{}", "Using github"],
  ["WebFetch", "https://example.com", "Searching the web"],
])("puts %s %j into words", (name, inputPreview, text) => {
  expect(doing({ currentTool: { name, inputPreview } } as never)).toBe(text);
});

it.each([
  [59_000, ""],
  [60_000, "1m"],
  [3_600_000, "1h"],
  [172_800_000, "2d"],
  [-5_000, ""],
])("shortens %i ms to %s", (age, text) => {
  expect(elapsed(0, age)).toBe(text);
});

it.each([
  ["npm test", false],
  ["npm test…", true],
  ["bash -lc rm -rf /tmp/a… --force", true],
  ['{"script":"rm -rf…"}', true],
  ["", true],
])("knows whether %j is all there is", (preview, cut) => {
  expect(isCut(preview)).toBe(cut);
});

it("reserves the working mark for evidence of work", () => {
  for (const state of ["starting", "idle"]) {
    const all = from([], { 4: terminal(4, { state }) });
    expect(describeAgent("4", all)?.mark).toBe("");
  }
  expect(
    describeAgent("x", from([agent("x", { phase: "starting" })]))?.mark,
  ).toBe("");
});

describe("shared processes and chats", () => {
  it.each(["claude", "codex"])(
    "keeps the strongest %s pane despite the active idle tab",
    (provider) => {
      const working = terminal(1, {
        agent: provider,
        sessionId: "same",
        state: "working",
        stateSince: 10,
      });
      const idle = terminal(2, {
        agent: provider,
        sessionId: "same",
        state: "idle",
        stateSince: 99,
      });
      for (const terminals of [
        { 1: working, 2: idle },
        { 2: idle, 1: working },
      ]) {
        const sources = from([], terminals, { activeTabId: 2 });
        expect(keys(arrange(sources))).toEqual(["1"]);
        expect(describeAgent("1", sources)?.since).toBe(10);
      }
      expect(keys(arrange(from([], { 2: idle })))).toEqual(["2"]);
    },
  );
  it("keeps No project visible when only unloaded history remains", () => {
    const projects = board([], from([], {}, { chatsMore: 7 }));
    expect(projects).toMatchObject([{ root: "", name: "No project", more: 7 }]);
  });
  it("puts quiet sessions without a project last, and busy ones below the open projects", () => {
    const row = (
      key: string,
      projectRoot: string | null,
      presence: string,
    ) => ({
      key,
      provider: "claude",
      sessionId: key,
      name: key,
      cwd: "/x",
      projectRoot,
      presence,
      place: "claudeApp",
      since: 1,
      startedAt: 1,
      lastActiveAt: 5,
      liveProcessCount: 1,
    });
    const order = (presence: string, held?: ReturnType<typeof board>) => {
      const sources = from(
        [],
        {},
        {
          found: {
            a: row("a", null, presence),
            b: row("b", "/work/zoo", "idle"),
            c: row("c", "/work/old", "saved"),
          } as never,
        },
      );
      return board(arrange(sources), sources, held);
    };
    const roots = (list: ReturnType<typeof board>) => list.map((p) => p.root);
    const quiet = order("idle");
    expect(roots(quiet)).toEqual(["/work/zoo", "/work/old", ""]);
    expect(quiet.at(-1)).toMatchObject({ last: true, at: 5 });
    expect(roots(order("working"))).toEqual(["/work/zoo", "", "/work/old"]);
    expect(roots(order("waiting", quiet))).toEqual(roots(quiet));
  });
});

it("uses the stronger external process's provider action key and keeps the pane", () => {
  const t = terminal(1, { sessionId: "same", state: "idle" });
  const sources = from(
    [],
    { 1: t },
    {
      found: {
        "claude:same": {
          key: "claude:same",
          provider: "claude",
          sessionId: "same",
          name: "Fixture",
          cwd: "/work/app",
          projectRoot: null,
          presence: "waiting",
          place: "claudeApp",
          since: 20,
          startedAt: 1,
          lastActiveAt: 20,
          action: "reveal",
          liveProcessCount: 2,
          possibleDuplicate: false,
          branch: null,
          worktree: null,
          model: null,
          effort: null,
          context: null,
          parent: null,
          unavailable: null,
        },
      },
    },
  );
  expect(keys(arrange(sources))).toEqual(["1"]);
  expect(describeAgent("1", sources)).toMatchObject({
    mark: "needs",
    since: 20,
    action: "reveal",
    actionKey: "claude:same",
    liveProcessCount: 2,
    project: "",
  });
  expect(board(arrange(sources), sources)[0].name).toBe("No project");
});

it("makes retained worker results visible on a detached or stale lead", () => {
  for (const patch of [{ phase: "stopped" as const }, { observed: stale }]) {
    const item = describeAgent(
      "lead",
      from([agent("lead", { ...patch, queuedMessages: 1 })]),
    );
    expect(item?.state).toBe("results waiting for lead");
  }
});

it("shows why a turn failed, not what was said before it", () => {
  const preview =
    "Two of three files are done.\n\nYou've hit your usage limit.";
  const item = describeAgent(
    "worker",
    from([
      agent("worker", {
        phase: "idle",
        lastResult: { ...result, status: "failed", preview } as never,
      }),
    ]),
  );
  expect(item).toMatchObject({
    mark: "failed",
    news: "You've hit your usage limit.",
    result: preview,
  });
});
