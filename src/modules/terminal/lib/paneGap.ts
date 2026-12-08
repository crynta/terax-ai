import type { PaneGap } from "@/modules/settings/store";
import type { SplitDir } from "./panes";

/** Herdr's card radius. */
export const PANE_CARD_RADIUS = 11;

/** Which sides of the tab's pane area a pane touches. */
export type PaneEdges = {
  top: boolean;
  right: boolean;
  bottom: boolean;
  left: boolean;
};

export const ALL_EDGES: PaneEdges = {
  top: true,
  right: true,
  bottom: true,
  left: true,
};

/** Width of the divider between two panes, in CSS pixels. Off keeps a 1 px line. */
export function paneGapPx(gap: PaneGap): number {
  return gap === "off" ? 1 : Number(gap);
}

/** The sides of its parent that child `index` of `count` still touches. */
export function childEdges(
  parent: PaneEdges,
  dir: SplitDir,
  index: number,
  count: number,
): PaneEdges {
  const first = index === 0;
  const last = index === count - 1;
  return dir === "row"
    ? { ...parent, left: parent.left && first, right: parent.right && last }
    : { ...parent, top: parent.top && first, bottom: parent.bottom && last };
}

/**
 * Corner radii of a pane card, clockwise from top left. With gaps every pane is
 * its own rounded card; with gaps off the panes form one sheet, so only the
 * corners of the whole area round and inner corners stay square.
 */
export function paneCardRadii(
  gap: PaneGap,
  edges: PaneEdges,
): [number, number, number, number] {
  if (gap !== "off") {
    return [
      PANE_CARD_RADIUS,
      PANE_CARD_RADIUS,
      PANE_CARD_RADIUS,
      PANE_CARD_RADIUS,
    ];
  }
  const r = (a: boolean, b: boolean) => (a && b ? PANE_CARD_RADIUS : 0);
  return [
    r(edges.top, edges.left),
    r(edges.top, edges.right),
    r(edges.bottom, edges.right),
    r(edges.bottom, edges.left),
  ];
}
