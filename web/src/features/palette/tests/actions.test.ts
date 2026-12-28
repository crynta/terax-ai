import type { SpaceMeta_Serialize, Tab_Serialize } from "@/core/commands";
import { paletteActions } from "@/features/palette/actions";
import { expect, it, vi } from "vitest";

it("routes catalogue and workspace rows to their shell actions and keeps contextual reasons and shortcuts", () => {
  const tab: Tab_Serialize = {
    id: 7,
    kind: "editor",
    path: "/doc",
    title: "doc",
    cold: false,
    dirty: false,
    preview: false,
    overrideLanguage: null,
  };
  const space: SpaceMeta_Serialize = {
    id: "a",
    name: "Project",
    env: { kind: "local" },
    root: null,
    createdAt: null,
    updatedAt: null,
  };
  const ctx: Parameters<typeof paletteActions>[0] = {
    handlers: {
      "tab.new": vi.fn(),
      "pane.source": vi.fn(),
      "view.zoomReset": vi.fn(),
    },
    shortcut: () => "Ctrl K",
    openShortcuts: vi.fn(),
    openGit: vi.fn(),
    newSpace: vi.fn(),
    switchSpace: vi.fn(),
    switchTab: vi.fn(),
    activeSpaceId: "a",
    spaces: [space, { ...space, id: "b", name: "Notes" }],
    activeTab: tab,
    tabs: [tab],
    root: null,
    searchable: false,
    canSplit: false,
  };
  const rows = paletteActions(ctx);
  const row = (id: string) => {
    const action = rows.find((item) => item.id === id);
    if (!action) throw new Error(`Missing palette action ${id}`);
    return action;
  };
  expect(new Set(rows.map((item) => item.id)).size).toBe(rows.length);
  for (const item of rows) expect(typeof item.run, item.id).toBe("function");
  expect(row("pane.splitRight").disabledReason).toBe("Four panes at most");
  expect(
    paletteActions({ ...ctx, canSplit: true }).find(
      (item) => item.id === "pane.splitRight",
    )?.disabledReason,
  ).toBeUndefined();
  expect(row("explorer.search").disabledReason).toBe("No folder open");
  expect(row("tab.close").disabledReason).toBe("Last tab");
  expect(row("spaces.switch.a").disabledReason).toBe("Current space");
  expect(row("tabs.switch.7").disabledReason).toBe("Current tab");
  expect(row("tab.new").shortcutLabel).toBe("Ctrl K");
  for (const id of [
    "shortcuts.open",
    "spaces.new",
    "git.graph",
    "tab.new",
    "git.source",
    "view.zoomReset",
    "spaces.switch.b",
  ])
    row(id).run();
  for (const action of [
    ctx.openShortcuts,
    ctx.newSpace,
    ctx.openGit,
    ...Object.values(ctx.handlers),
  ])
    expect(action).toHaveBeenCalledOnce();
  expect(ctx.switchSpace).toHaveBeenCalledExactlyOnceWith("b");
});

const ctx: Parameters<typeof paletteActions>[0] = {
  handlers: {},
  shortcut: () => "",
  openShortcuts: vi.fn(),
  openGit: vi.fn(),
  newSpace: vi.fn(),
  switchSpace: vi.fn(),
  switchTab: vi.fn(),
  spaces: [],
  tabs: [],
  root: null,
  searchable: false,
  canSplit: false,
};

it("goes to the agents only where there are any", () => {
  const goToAgents = vi.fn();
  paletteActions({ ...ctx, handlers: { "agents.focus": goToAgents } })
    .find(({ id }) => id === "agents.focus")
    ?.run();
  expect(goToAgents).toHaveBeenCalled();
});

it("finds the setup of the agents by what people call them", () => {
  const setUpAgents = vi.fn();
  const action = paletteActions({ ...ctx, setUpAgents }).find(
    ({ id }) => id === "agent.setup",
  );
  expect(action?.title).toBe("Set up agents");
  expect(action?.keywords).toEqual(
    expect.arrayContaining(["claude", "codex", "hooks"]),
  );
  action?.run?.();
  expect(setUpAgents).toHaveBeenCalledOnce();
});
