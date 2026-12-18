import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import { create } from "zustand";
import { leafIds } from "./panes";
import { zoomedLeaf } from "./paneZoom";

/**
 * The pane shown over the current tab without switching to it (Herdr's peek).
 * One at a time; it closes when the shown tab changes.
 */
export const usePeekStore = create<{
  leafId: number | null;
  open: (leafId: number) => void;
  close: () => void;
}>((set) => ({
  leafId: null,
  open: (leafId) => set({ leafId }),
  close: () => set((s) => (s.leafId === null ? s : { leafId: null })),
}));

/**
 * The tab a peek shows a pane of: a live, non-board terminal tab other than
 * the shown one. A pane of the shown tab is simply focused, so it is no peek,
 * and nothing is peeked over a tab that is not a terminal (the terminal layer,
 * where a peek draws, is hidden then).
 */
export function peekedTab(
  tabs: readonly Tab[],
  activeId: number,
  peekLeaf: number | null,
): TerminalTab | undefined {
  if (peekLeaf === null) return undefined;
  const shown = tabs.find((t) => t.id === activeId);
  if (shown?.kind !== "terminal") return undefined;
  return tabs.find(
    (t): t is TerminalTab =>
      t.kind === "terminal" &&
      !t.cold &&
      t.id !== activeId &&
      !t.board &&
      leafIds(t.paneTree).includes(peekLeaf),
  );
}

/**
 * The panes the user is looking at: under a peek only the peeked one (the
 * shown tab steps aside), on a board the tiles inside its viewport
 * (`boardVisible`), else the focused pane of the shown terminal tab (in a
 * zoomed tab that is the zoomed one). A split's other panes are visible but
 * not watched, so a turn ending there stays unseen until it gets focus.
 */
export function leavesLookedAt(
  tabs: readonly Tab[],
  activeId: number,
  peekLeaf: number | null,
  zoomed: Readonly<Record<number, string>>,
  boardVisible: Readonly<Record<number, true>>,
): number[] {
  if (peekLeaf !== null && peekedTab(tabs, activeId, peekLeaf)) {
    return [peekLeaf];
  }
  const tab = tabs.find((t) => t.id === activeId);
  if (tab?.kind !== "terminal") return [];
  const leaves = leafIds(tab.paneTree);
  if (tab.board) return leaves.filter((leafId) => leafId in boardVisible);
  const zoomedId = zoomedLeaf(zoomed[tab.id], leaves, tab.activeLeafId);
  if (zoomedId !== null) return [zoomedId];
  return leaves.includes(tab.activeLeafId) ? [tab.activeLeafId] : [];
}

/**
 * Whether a peek covers the shown tab. Pane and tab commands then leave the
 * hidden tab alone: closing ends the peek, split, zoom, swap and focus moves
 * do nothing.
 */
export function isPeeking(tabs: readonly Tab[], activeId: number): boolean {
  return (
    peekedTab(tabs, activeId, usePeekStore.getState().leafId) !== undefined
  );
}
