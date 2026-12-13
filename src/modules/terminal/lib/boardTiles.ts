import { create } from "zustand";

/**
 * The board tiles inside their board's viewport, by pane. Tiles outside it
 * release presentation, so their panes are not on screen; the board reports
 * each tile only when it crosses the viewport's edge.
 */
export const useBoardTilesStore = create<{
  visible: Readonly<Record<number, true>>;
  setVisible: (leafId: number, visible: boolean) => void;
}>((set) => ({
  visible: {},
  setVisible: (leafId, visible) =>
    set((s) => {
      if (leafId in s.visible === visible) return s;
      const next = { ...s.visible };
      if (visible) next[leafId] = true;
      else delete next[leafId];
      return { visible: next };
    }),
}));
