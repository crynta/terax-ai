import type { Tab_Serialize } from "@/core/commands";
import { commands } from "@/core/commands";
import { nameText, tabNames } from "@/features/tabs";
import { findPlaces } from "@/features/tabs/places";
import { workspaceTabs, workspaceDirectory } from "@/features/tabs/tabNames";
import {
  commandEnded,
  commandStarted,
} from "@/features/terminal/lib/commandTrackerLoader";
import { flush } from "solid-js";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";

const D = "/Users/mira/Dev";
const trees: Record<string, [string, string][]> = {
  [`${D}/harbor`]: [
    [`${D}/harbor`, "main"],
    [`${D}/harbor/.wt/berths`, "feat/berths"],
    ["/Users/mira/.codex/wt/ab12/harbor", "fix/tides"],
  ],
  [`${D}/lantern`]: [[`${D}/lantern`, "main"]],
  "/Users/mira": [["/Users/mira", "main"]],
};
const folders = [
  "/Users/mira",
  "/Users/mira/Videos/channel",
  `${D}/harbor`,
  `${D}/harbor/web/src`,
  `${D}/harbor/web`,
  `${D}/harbor/a/b/c`,
  `${D}/harbor/d/b/c`,
  `${D}/harbor/.wt/berths`,
  `${D}/lantern/web`,
  "/Users/mira/.codex/wt/ab12/harbor",
];

const tab = (id: number, cwd: string | null = null, patch = {}) =>
  ({
    id,
    kind: "terminal",
    title: "zsh",
    cwd,
    private: false,
    activeLeafId: id * 10,
    tree: { kind: "leaf", id: id * 10, slotId: null, cwd },
    customTitle: null,
    ...patch,
  }) as Tab_Serialize;
const agent = (
  tabId: number,
  title: string | null,
  name = "claude",
  leafId = tabId * 10,
) => ({ tabId, leafId, title, session: { agent: name } }) as never;
const shells = (...paths: string[]) =>
  paths.map((path, index) => tab(index + 1, path));
const texts = (tabs: Tab_Serialize[], agents = {}) => {
  flush();
  const names = tabNames(tabs, agents);
  return tabs.map(({ id }) => nameText(names.get(id)));
};

beforeAll(async () => {
  vi.spyOn(commands, "gitWorktreeList").mockImplementation(async (path) => {
    const all = Object.values(trees).find((list) =>
      list.some(([root]) => path === root || path.startsWith(`${root}/`)),
    );
    if (!all) throw new Error("not a git repository");
    return all.map(([root, branch], index) => ({
      path: root,
      branch,
      bare: false,
      isMain: !index,
    })) as never;
  });
  vi.useFakeTimers();
  findPlaces(folders, undefined);
  await vi.runAllTimersAsync();
  vi.useRealTimers();
});
beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  for (let id = 1; id < 9; id++) commandEnded(id * 10);
  vi.useRealTimers();
});

it("names a tab after the person's own name, its session or its folder", () => {
  const one = (patch: object, agents: object) =>
    texts([tab(1, "/work/app", patch)], agents)[0];
  expect(one({}, {})).toBe("app");
  expect(one({}, { 1: agent(1, "Fix login") })).toBe("Fix login");
  expect(one({}, { 1: agent(1, null) })).toBe("Claude");
  const split = {
    1: agent(1, "Other pane", "claude", 11),
    2: agent(1, null, "codex"),
  };
  expect(one({}, split)).toBe("Codex");
  const own = { 1: agent(1, "Fix login") };
  expect(one({ customTitle: "Mine" }, own)).toBe("Mine");
  expect(one({ private: true }, own)).toBe("app");
  expect(texts([tab(1)])).toEqual(["zsh"]);
});

it("names a shell by its path below the project", () => {
  expect(
    texts(shells(`${D}/harbor`, `${D}/harbor/web/src`, "/Users/mira")),
  ).toEqual(["harbor", "web/src", "mira"]);
  expect(texts(shells("/Users/mira/Videos/channel"))).toEqual(["channel"]);
});

it("follows the pane in use", () => {
  const tree = {
    kind: "split",
    id: 1,
    children: [
      { kind: "leaf", id: 10, cwd: `${D}/harbor/web` },
      { kind: "leaf", id: 11, cwd: `${D}/lantern/web` },
    ],
  };
  expect(texts([tab(1, `${D}/harbor`, { tree, activeLeafId: 10 })])).toEqual([
    "web",
  ]);
});

it("adds the project, the branch or more of the path only where names clash", () => {
  expect(texts(shells(`${D}/harbor/web`, `${D}/lantern/web`))).toEqual([
    "harbor/web",
    "lantern/web",
  ]);
  expect(
    texts(shells(`${D}/harbor`, "/Users/mira/.codex/wt/ab12/harbor")),
  ).toEqual(["harbor", "harbor · fix/tides"]);
  expect(texts(shells(`${D}/harbor`, `${D}/harbor/.wt/berths`))).toEqual([
    "harbor",
    "berths",
  ]);
  expect(texts(shells(`${D}/harbor/a/b/c`, `${D}/harbor/d/b/c`))).toEqual([
    "harbor/a/b/c",
    "harbor/d/b/c",
  ]);
  expect(texts(shells("/tmp/a/out", "/tmp/b/out"))).toEqual(["a/out", "b/out"]);
});

it("numbers what is the same, and keeps the numbers", () => {
  const all = shells(`${D}/harbor`, `${D}/harbor`, `${D}/harbor`);
  expect(texts(all)).toEqual(["harbor", "harbor 2", "harbor 3"]);
  expect(texts([all[2], all[1]])).toEqual(["harbor 3", "harbor 2"]);
  expect(texts([...all.slice(1), tab(4, `${D}/harbor`)])).toEqual([
    "harbor 2",
    "harbor 3",
    "harbor",
  ]);
  expect(texts([all[2]])).toEqual(["harbor"]);
  const agents = { 1: agent(1, null), 2: agent(2, null), 3: agent(3, null) };
  expect(
    texts(shells(`${D}/harbor`, `${D}/lantern/web`, `${D}/harbor`), agents),
  ).toEqual(["Claude · harbor", "Claude · web", "Claude · harbor 2"]);
  const mine = tab(1, `${D}/harbor`, { customTitle: "harbor" });
  expect(texts([mine, tab(2, `${D}/harbor`)])).toEqual(["harbor", "harbor"]);
});

it("adds a program that runs for a while, and leaves the name in front alone", async () => {
  const pane = { hidden: () => false, alive: async () => true };
  const tabs = shells(`${D}/harbor`, `${D}/harbor`);
  commandStarted(10, "git status", pane);
  await vi.advanceTimersByTimeAsync(2000);
  commandEnded(10);
  await vi.advanceTimersByTimeAsync(5000);
  expect(texts(tabs)).toEqual(["harbor", "harbor 2"]);
  commandStarted(20, "pnpm dev --token abc", pane);
  await vi.dynamicImportSettled();
  await vi.advanceTimersByTimeAsync(3100);
  expect(texts(tabs)).toEqual(["harbor", "harbor 2 · pnpm"]);
  expect(texts([tabs[0], tab(2, `${D}/harbor`, { private: true })])[1]).toBe(
    "harbor 2",
  );
  expect(texts(tabs, { 1: agent(2, "Fix login") })[1]).toBe("Fix login");
  commandEnded(20);
  expect(texts(tabs)).toEqual(["harbor", "harbor 2"]);
});

it("keeps terminal launches and background Markdown beside their own checkout", () => {
  const file = {
    id: 4,
    title: "guide.md",
    kind: "markdown",
    path: "/work/repo/docs/guide.md",
    cold: false,
  } as Tab_Serialize;
  const view = {
    tabs: [
      tab(1, "/work"),
      tab(2, "/work/repo"),
      tab(3, "/private", { private: true }),
      file,
    ],
    activeTabId: 1,
    tabMru: [1, 3, 2, 4],
    tabGroups: [{ tabs: [2, 4], activeTabId: 4 }],
  };
  expect(workspaceDirectory(view, file)).toBe("/work/repo");
  expect(workspaceDirectory({ ...view, tabGroups: [] }, file)).toBe(
    "/work/repo/docs",
  );
  expect(workspaceDirectory(view, view.tabs[2])).toBeNull();
  expect(
    workspaceDirectory({ ...view, tabs: view.tabs.slice().reverse() }, file),
  ).toBe("/work/repo");
});

it("keeps the names of explicitly named workspaces when checkouts differ", () => {
  const tabs = shells(`${D}/harbor`, `${D}/lantern`).map((t) => ({
    ...t,
    customTitle: "Review",
  }));
  const groups = new Map(
    tabs.map((t) => [t.id, { tabs: [t.id, t.id + 10], activeTabId: t.id }]),
  );
  const names = tabNames(tabs, undefined, false, groups);
  expect([...names.values()].map((n) => n.name)).toEqual([
    "Review",
    "Review 2",
  ]);
});

it("keeps explicit workspaces distinct even in one checkout and remembers the selected local tab", () => {
  const tabs = [
    ...shells(`${D}/harbor`, `${D}/harbor`, `${D}/lantern`),
    { id: 4, kind: "preview", title: "Preview" } as Tab_Serialize,
  ];
  const view = {
    tabs,
    activeTabId: 4,
    tabMru: [4, 1],
    tabGroups: [{ tabs: [1, 4], activeTabId: 4 }],
  };
  const rows = workspaceTabs(view);
  expect(rows.top.map((t) => t.id)).toEqual([1, 2, 3]);
  expect(rows.local.map((t) => t.id)).toEqual([1, 4]);
  expect(rows.active).toBe(1);
  expect(workspaceTabs({ ...view, activeTabId: 2 }).local).toEqual([]);
  expect(workspaceTabs({ ...view, tabGroups: undefined }).top).toEqual(tabs);
});
