import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Listed = Record<string, unknown>;
type Entry =
  | {
      group: true;
      tab: number;
      title: string;
      terminals: Listed[];
      boxes: number[][];
    }
  | { group: false; terminal: Listed };
type Helpers = {
  paneGroups(terminals: unknown): Entry[];
  paneIcon(
    boxes: number[][],
    size: number,
    gap: number,
  ): { x: number; y: number; w: number; h: number }[];
};

// The phone page's own file, run as the browser runs it: a plain script on the global object.
function load(): Helpers {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/screen.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxScreen?: Helpers } = {};
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxScreen) throw new Error("screen.js did not load");
  return sandbox.TeraxScreen;
}

const page = load();
const plain = <T>(value: T): T => JSON.parse(JSON.stringify(value));

const lone = (leaf: number, tab = leaf): Listed => ({ leaf, tab, title: "t" });
const pane = (leaf: number, tab: number, box: unknown): Listed => ({
  leaf,
  tab,
  title: "t",
  tabTitle: "Split",
  pane: box,
});

const shape = (entries: Entry[]) =>
  entries.map((entry) =>
    entry.group
      ? entry.terminals.map((t) => t.leaf)
      : (entry.terminal.leaf as number),
  );

describe("paneGroups", () => {
  it("groups the panes of a split tab in list order and keeps lone tabs plain", () => {
    const list = [
      lone(1),
      pane(31, 3, [0, 0, 0.5, 1]),
      pane(32, 3, [0.5, 0, 0.5, 0.5]),
      pane(33, 3, [0.5, 0.5, 0.5, 0.5]),
      lone(4),
    ];
    const entries = plain(page.paneGroups(list));
    expect(shape(entries)).toEqual([1, [31, 32, 33], 4]);
    expect(entries[1]).toMatchObject({
      group: true,
      tab: 3,
      title: "Split",
      boxes: [
        [0, 0, 0.5, 1],
        [0.5, 0, 0.5, 0.5],
        [0.5, 0.5, 0.5, 0.5],
      ],
    });
  });

  it("accepts rounded thirds", () => {
    const list = [
      pane(1, 9, [0, 0, 0.333, 1]),
      pane(2, 9, [0.333, 0, 0.334, 1]),
      pane(3, 9, [0.667, 0, 0.333, 1]),
    ];
    expect(shape(plain(page.paneGroups(list)))).toEqual([[1, 2, 3]]);
  });

  it("falls back to plain rows when anything is malformed", () => {
    const half = (leaf: number, box: unknown, extra: Listed = {}) => ({
      ...pane(leaf, 5, box),
      ...extra,
    });
    const bad: Listed[][] = [
      [half(1, [0, 0, 0.5, 1]), half(2, [0.5, 0, 0.5])],
      [half(1, [0, 0, 0.5, 1]), half(2, [0.5, 0, 0.6, 1])],
      [half(1, [0, 0, 0.5, 1]), half(2, [0.5, 0, Number.NaN, 1])],
      [half(1, [0, 0, 0.5, 1]), half(2, ["0.5", 0, 0.5, 1])],
      [half(1, [-0.1, 0, 0.5, 1]), half(2, [0.5, 0, 0.5, 1])],
      [half(1, [0, 0, 0.5, 1]), half(2, [0.4, 0, 0.5, 1])],
      [half(1, [0, 0, 0.5, 1]), half(2, [0.5, 0, 0.5, 0.5])],
      [half(1, [0, 0, 0.5, 1], { tabTitle: 7 }), half(2, [0.5, 0, 0.5, 1])],
      [half(1, [0, 0, 0.5, 1], { tab: "5" }), half(2, [0.5, 0, 0.5, 1])],
      [half(1, [0, 0, 1, 1])],
    ];
    for (const list of bad) {
      const entries = plain(page.paneGroups(list));
      expect(entries.every((entry) => !entry.group)).toBe(true);
      expect(entries).toHaveLength(list.length);
    }
  });

  it("bounds the size of a group", () => {
    const list = Array.from({ length: 17 }, (_, i) =>
      pane(i, 1, [i / 17, 0, 1 / 17, 1]),
    );
    expect(page.paneGroups(list).every((entry) => !entry.group)).toBe(true);
    const fits = list
      .slice(0, 16)
      .map((t, i) => ({ ...t, pane: [i / 16, 0, 1 / 16, 1] }));
    expect(shape(plain(page.paneGroups(fits)))).toHaveLength(1);
  });

  it("tolerates a list that is not one", () => {
    expect(page.paneGroups(null)).toHaveLength(0);
    expect(plain(page.paneGroups([null]))).toEqual([
      { group: false, terminal: null },
    ]);
  });
});

describe("paneIcon", () => {
  it("leaves a gap where panes meet and none at the icon's edge", () => {
    const rects = plain(
      page.paneIcon(
        [
          [0, 0, 0.5, 1],
          [0.5, 0, 0.5, 0.5],
          [0.5, 0.5, 0.5, 0.5],
        ],
        20,
        2,
      ),
    );
    expect(rects).toEqual([
      { x: 0, y: 0, w: 9, h: 20 },
      { x: 11, y: 0, w: 9, h: 9 },
      { x: 11, y: 11, w: 9, h: 9 },
    ]);
  });

  it("keeps a sliver of a tiny pane visible", () => {
    const [rect] = plain(page.paneIcon([[0.5, 0, 0.01, 1]], 20, 2));
    expect(rect.w).toBe(1);
  });
});
