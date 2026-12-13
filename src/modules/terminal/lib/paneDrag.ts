import { create } from "zustand";
import type { PaneEdge } from "./panes";

export type PaneRect = {
  left: number;
  top: number;
  width: number;
  height: number;
};

/**
 * Where a pane dropped at (x, y) lands on `rect`: the outer quarter nearest an
 * edge places it beside the pane on that edge, the middle swaps the two
 * (Herdr's rule). `undefined` when the point is outside.
 */
export function dropZone(
  rect: PaneRect,
  x: number,
  y: number,
): PaneEdge | null | undefined {
  if (rect.width <= 0 || rect.height <= 0) return undefined;
  const fx = (x - rect.left) / rect.width;
  const fy = (y - rect.top) / rect.height;
  if (fx < 0 || fx > 1 || fy < 0 || fy > 1) return undefined;
  const edges: Array<[number, PaneEdge]> = [
    [fx, "left"],
    [1 - fx, "right"],
    [fy, "top"],
    [1 - fy, "bottom"],
  ];
  let nearest = edges[0];
  for (const entry of edges) if (entry[0] < nearest[0]) nearest = entry;
  return nearest[0] < 0.25 ? nearest[1] : null;
}

/** Pointer travel before a press on the grip becomes a drag. */
export const PANE_DRAG_THRESHOLD_PX = 4;

export type PaneDragState = {
  tabId: number;
  leafId: number;
  /** The pane under the pointer, and where on it the dragged pane would land. */
  target: { leafId: number; edge: PaneEdge | null } | null;
};

export const usePaneDragStore = create<{
  drag: PaneDragState | null;
  set: (drag: PaneDragState | null) => void;
}>((set) => ({
  drag: null,
  set: (drag) => set({ drag }),
}));

let activeDrag: { leafId: number; cancel: () => void } | null = null;

/**
 * Registers the drag in progress so it can be ended from outside its grip.
 * Returns the release to call when the drag ends on its own.
 */
export function trackPaneDrag(leafId: number, cancel: () => void): () => void {
  activeDrag?.cancel();
  const entry = { leafId, cancel };
  activeDrag = entry;
  return () => {
    if (activeDrag === entry) activeDrag = null;
  };
}

/** Ends a drag of this pane without moving it (its grip went away). */
export function cancelPaneDrag(leafId: number): void {
  if (activeDrag?.leafId === leafId) activeDrag.cancel();
}
