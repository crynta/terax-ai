import { create } from "zustand";

/** Identifies a tab's set of panes; leaf ids are never reused, so a changed set never matches again. */
export function paneSetKey(leaves: readonly number[]): string {
  return [...leaves].sort((a, b) => a - b).join(",");
}

/**
 * The pane a zoomed tab shows alone, or null. A zoom follows the focused pane, so
 * moving focus moves the zoom, and it ends when the tab gains or loses a pane
 * (`paneSet` is the tab's `paneSetKey` when zoomed) or is down to one.
 */
export function zoomedLeaf(
  paneSet: string | undefined,
  leaves: readonly number[],
  activeLeafId: number,
): number | null {
  if (paneSet === undefined || leaves.length < 2) return null;
  if (paneSet !== paneSetKey(leaves) || !leaves.includes(activeLeafId)) {
    return null;
  }
  return activeLeafId;
}

/** The zoom entries still in effect: tabs that exist and kept the panes they were zoomed with. */
export function liveZooms(
  zoomed: Readonly<Record<number, string>>,
  tabs: ReadonlyMap<number, readonly number[]>,
): Readonly<Record<number, string>> {
  let changed = false;
  const next: Record<number, string> = {};
  for (const [key, paneSet] of Object.entries(zoomed)) {
    const leaves = tabs.get(Number(key));
    if (leaves && leaves.length > 1 && paneSetKey(leaves) === paneSet) {
      next[Number(key)] = paneSet;
    } else {
      changed = true;
    }
  }
  return changed ? next : zoomed;
}

type PaneZoomStore = {
  /** The pane set of each zoomed tab, by tab id. */
  zoomed: Readonly<Record<number, string>>;
  toggle: (tabId: number, leaves: readonly number[]) => void;
  /** Ends zooms whose tab closed or whose panes changed. */
  prune: (tabs: ReadonlyMap<number, readonly number[]>) => void;
};

export const usePaneZoomStore = create<PaneZoomStore>((set) => ({
  zoomed: {},
  toggle: (tabId, leaves) =>
    set((s) => {
      const next = { ...s.zoomed };
      const key = paneSetKey(leaves);
      if (next[tabId] === key || leaves.length < 2) {
        if (!(tabId in next)) return s;
        delete next[tabId];
      } else {
        next[tabId] = key;
      }
      return { zoomed: next };
    }),
  prune: (tabs) =>
    set((s) => {
      const zoomed = liveZooms(s.zoomed, tabs);
      return zoomed === s.zoomed ? s : { zoomed };
    }),
}));
