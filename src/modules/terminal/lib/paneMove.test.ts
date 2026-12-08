import { describe, expect, it } from "vitest";
import { dropZone } from "@/modules/terminal/lib/paneDrag";
import { leafIds, moveLeaf, type PaneNode } from "@/modules/terminal/lib/panes";

const leaf = (id: number, cwd?: string): PaneNode => ({
  kind: "leaf",
  id,
  cwd,
});
const row = (id: number, ...children: PaneNode[]): PaneNode => ({
  kind: "split",
  id,
  dir: "row",
  children,
});
const col = (id: number, ...children: PaneNode[]): PaneNode => ({
  kind: "split",
  id,
  dir: "col",
  children,
});

describe("moveLeaf", () => {
  it("swaps two panes when dropped in the middle, keeping slots", () => {
    const next = moveLeaf(row(10, leaf(1), leaf(2)), 1, 2, null, 99);
    expect(leafIds(next)).toEqual([2, 1]);
    expect(next).toEqual(
      row(
        10,
        { kind: "leaf", id: 2, slotId: 1 } as PaneNode,
        { kind: "leaf", id: 1, slotId: 2 } as PaneNode,
      ),
    );
  });

  it("stacks a pane under another", () => {
    const next = moveLeaf(row(10, leaf(1), leaf(2)), 1, 2, "bottom", 99);
    expect(next).toEqual(col(99, leaf(2), leaf(1)));
  });

  it("places a pane on the left of another in the same row", () => {
    const next = moveLeaf(row(10, leaf(1), leaf(2), leaf(3)), 3, 1, "left", 99);
    expect(next).toEqual(row(10, leaf(3), leaf(1), leaf(2)));
  });

  it("splits the target when the edge crosses its split", () => {
    const tree = row(10, leaf(1), col(20, leaf(2), leaf(3)));
    expect(moveLeaf(tree, 1, 3, "right", 99)).toEqual(
      col(20, leaf(2), row(99, leaf(3), leaf(1))),
    );
  });

  it("keeps the moved pane's folder and drops slot ids", () => {
    const tree = row(
      10,
      { kind: "leaf", id: 1, slotId: 2, cwd: "/a" },
      {
        kind: "leaf",
        id: 2,
        slotId: 1,
      },
    );
    expect(moveLeaf(tree, 1, 2, "top", 99)).toEqual(
      col(99, leaf(1, "/a"), leaf(2)),
    );
  });

  it("leaves the tree alone for a missing or identical target", () => {
    const tree = row(10, leaf(1), leaf(2));
    expect(moveLeaf(tree, 1, 1, "left", 99)).toBe(tree);
    expect(moveLeaf(tree, 1, 7, "left", 99)).toBe(tree);
  });
});

describe("dropZone", () => {
  const rect = { left: 100, top: 100, width: 400, height: 200 };

  it("picks the nearest edge in the outer quarter", () => {
    expect(dropZone(rect, 110, 200)).toBe("left");
    expect(dropZone(rect, 490, 200)).toBe("right");
    expect(dropZone(rect, 300, 110)).toBe("top");
    expect(dropZone(rect, 300, 290)).toBe("bottom");
  });

  it("swaps in the middle", () => {
    expect(dropZone(rect, 300, 200)).toBeNull();
  });

  it("is undefined outside the pane or for an empty one", () => {
    expect(dropZone(rect, 99, 200)).toBeUndefined();
    expect(dropZone({ ...rect, width: 0 }, 100, 200)).toBeUndefined();
  });
});
