import {
  isLeaf,
  type PaneId,
  type PaneNode,
} from "@/modules/terminal/lib/panes";

/** A pane's place in its tab as [x, y, width, height], fractions of the tab. */
export type PaneBox = [number, number, number, number];

const round = (value: number) => Math.round(value * 1000) / 1000;

/**
 * Every pane's box in tree order. Splits are shared equally: the pane tree keeps no sizes (the
 * resizable panels hold them), and the phone only needs the arrangement. Edges are rounded
 * before widths so neighbours meet exactly.
 */
export function paneLayout(tree: PaneNode): Map<PaneId, PaneBox> {
  const boxes = new Map<PaneId, PaneBox>();
  const walk = (node: PaneNode, x: number, y: number, w: number, h: number) => {
    if (isLeaf(node)) {
      const left = round(x);
      const top = round(y);
      boxes.set(node.id, [
        left,
        top,
        round(round(x + w) - left),
        round(round(y + h) - top),
      ]);
      return;
    }
    const count = node.children.length;
    node.children.forEach((child, index) => {
      if (node.dir === "row") {
        walk(child, x + (w * index) / count, y, w / count, h);
      } else {
        walk(child, x, y + (h * index) / count, w, h / count);
      }
    });
  };
  walk(tree, 0, 0, 1, 1);
  return boxes;
}
