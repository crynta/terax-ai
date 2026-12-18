import type { Tab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it } from "vitest";
import { useBoardTilesStore } from "./boardTiles";
import { isPeeking, leavesLookedAt, peekedTab, usePeekStore } from "./peek";

function terminal(id: number, leaves: number[], extra: object = {}): Tab {
  const [first, ...rest] = leaves;
  const paneTree =
    rest.length === 0
      ? { kind: "leaf" as const, id: first ?? 0 }
      : {
          kind: "split" as const,
          id: id * 100,
          dir: "row" as const,
          children: leaves.map((leaf) => ({ kind: "leaf" as const, id: leaf })),
        };
  return {
    id,
    kind: "terminal",
    title: `t${id}`,
    paneTree,
    activeLeafId: first ?? 0,
    ...extra,
  } as Tab;
}

const tabs = [
  terminal(1, [10, 11]),
  terminal(2, [20, 21]),
  terminal(3, [30], { board: { run: "r", repo: "/r" } }),
  terminal(4, [40], { cold: true }),
];

describe("peekedTab", () => {
  it("finds the other tab holding the peeked pane", () => {
    expect(peekedTab(tabs, 1, 21)?.id).toBe(2);
  });

  it("is no peek while the shown tab is not a terminal, where it cannot draw", () => {
    const withEditor = [...tabs, { id: 9, kind: "editor", path: "/a" } as Tab];
    expect(peekedTab(withEditor, 9, 21)).toBeUndefined();
    expect(leavesLookedAt(withEditor, 9, 21, {}, {})).toEqual([]);
  });

  it("is no peek for the shown tab, a board, a cold tab or nothing", () => {
    expect(peekedTab(tabs, 1, 11)).toBeUndefined();
    expect(peekedTab(tabs, 1, 30)).toBeUndefined();
    expect(peekedTab(tabs, 1, 40)).toBeUndefined();
    expect(peekedTab(tabs, 1, null)).toBeUndefined();
    expect(peekedTab(tabs, 1, 99)).toBeUndefined();
  });
});

describe("leavesLookedAt", () => {
  it("is only the focused pane of the shown tab, not the rest of its split", () => {
    expect(leavesLookedAt(tabs, 1, null, {}, {})).toEqual([10]);
    const focusedRight = tabs.map((t) =>
      t.id === 1 ? ({ ...t, activeLeafId: 11 } as Tab) : t,
    );
    expect(leavesLookedAt(focusedRight, 1, null, {}, {})).toEqual([11]);
    // A focus id that names no pane of the tab watches nothing.
    const stale = tabs.map((t) =>
      t.id === 1 ? ({ ...t, activeLeafId: 99 } as Tab) : t,
    );
    expect(leavesLookedAt(stale, 1, null, {}, {})).toEqual([]);
  });

  it("is only the peeked pane while a peek covers the shown tab", () => {
    expect(leavesLookedAt(tabs, 1, 20, {}, {})).toEqual([20]);
  });

  it("is only the zoomed pane of a zoomed tab", () => {
    expect(leavesLookedAt(tabs, 1, null, { 1: "10,11" }, {})).toEqual([10]);
    // A zoom made with other panes no longer applies.
    expect(leavesLookedAt(tabs, 1, null, { 1: "10,12" }, {})).toEqual([10]);
  });

  it("ignores a peek of a pane in the shown tab", () => {
    expect(leavesLookedAt(tabs, 1, 11, { 1: "10,11" }, {})).toEqual([10]);
  });

  it("is only the board tiles inside the board's viewport", () => {
    const board = [
      ...tabs,
      terminal(5, [50, 51, 52], { board: { run: "q", repo: "/q" } }),
    ];
    expect(leavesLookedAt(board, 5, null, {}, {})).toEqual([]);
    expect(leavesLookedAt(board, 5, null, {}, { 50: true, 52: true })).toEqual([
      50, 52,
    ]);
    // A zoom record never narrows a board.
    expect(
      leavesLookedAt(board, 5, null, { 5: "50,51,52" }, { 51: true }),
    ).toEqual([51]);
  });

  it("is nothing for a tab that is not a terminal", () => {
    expect(leavesLookedAt(tabs, 9, null, {}, {})).toEqual([]);
  });
});

describe("useBoardTilesStore", () => {
  it("changes only when a tile crosses the viewport's edge", () => {
    const store = useBoardTilesStore;
    store.setState({ visible: {} });
    const empty = store.getState().visible;
    store.getState().setVisible(7, false);
    expect(store.getState().visible).toBe(empty);
    store.getState().setVisible(7, true);
    const shown = store.getState().visible;
    expect(shown).toEqual({ 7: true });
    store.getState().setVisible(7, true);
    expect(store.getState().visible).toBe(shown);
    store.getState().setVisible(7, false);
    expect(store.getState().visible).toEqual({});
  });
});

describe("isPeeking", () => {
  it("is true only while the peek shows a pane of another tab", () => {
    usePeekStore.getState().close();
    expect(isPeeking(tabs, 1)).toBe(false);
    usePeekStore.getState().open(20);
    expect(isPeeking(tabs, 1)).toBe(true);
    expect(isPeeking(tabs, 2)).toBe(false);
    usePeekStore.getState().close();
  });
});
