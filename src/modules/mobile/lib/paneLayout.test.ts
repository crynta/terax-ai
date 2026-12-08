import type { PaneNode } from "@/modules/terminal/lib/panes";
import { describe, expect, it } from "vitest";
import { paneLayout } from "./paneLayout";

const leaf = (id: number): PaneNode => ({ kind: "leaf", id });

describe("paneLayout", () => {
  it("covers the tab with a lone pane", () => {
    expect([...paneLayout(leaf(1))]).toEqual([[1, [0, 0, 1, 1]]]);
  });

  it("splits rows left to right and columns top to bottom, in tree order", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 9,
      dir: "row",
      children: [
        leaf(1),
        {
          kind: "split",
          id: 8,
          dir: "col",
          children: [leaf(2), leaf(3)],
        },
      ],
    };
    expect([...paneLayout(tree)]).toEqual([
      [1, [0, 0, 0.5, 1]],
      [2, [0.5, 0, 0.5, 0.5]],
      [3, [0.5, 0.5, 0.5, 0.5]],
    ]);
  });

  it("rounds thirds so neighbours meet and the last edge is the tab's", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 9,
      dir: "col",
      children: [leaf(1), leaf(2), leaf(3)],
    };
    const boxes = [...paneLayout(tree).values()];
    expect(boxes).toEqual([
      [0, 0, 1, 0.333],
      [0, 0.333, 1, 0.334],
      [0, 0.667, 1, 0.333],
    ]);
    for (let i = 1; i < boxes.length; i++) {
      const above = boxes[i - 1];
      expect(above[1] + above[3]).toBeCloseTo(boxes[i][1], 9);
    }
    const last = boxes[boxes.length - 1];
    expect(last[1] + last[3]).toBeCloseTo(1, 9);
  });
});
