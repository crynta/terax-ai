import { create } from "zustand";

/**
 * The pane a zoomed tab shows alone, or null. A zoom follows the focused pane, so
 * moving focus moves the zoom, and it ends when the tab gains or loses a pane
 * (`paneCount` is how many it had when zoomed) or is down to one.
 */
export function zoomedLeaf(
  paneCount: number | undefined,
  leaves: readonly number[],
  activeLeafId: number,
): number | null {
  if (paneCount === undefined || leaves.length < 2) return null;
  if (paneCount !== leaves.length || !leaves.includes(activeLeafId)) {
    return null;
  }
  return activeLeafId;
}

type PaneZoomStore = {
  /** Pane count of each zoomed tab, by tab id. */
  zoomed: Readonly<Record<number, number>>;
  toggle: (tabId: number, leaves: readonly number[]) => void;
};

export const usePaneZoomStore = create<PaneZoomStore>((set) => ({
  zoomed: {},
  toggle: (tabId, leaves) =>
    set((s) => {
      const next = { ...s.zoomed };
      if (tabId in next && next[tabId] === leaves.length) delete next[tabId];
      else if (leaves.length > 1) next[tabId] = leaves.length;
      else return s;
      return { zoomed: next };
    }),
}));
