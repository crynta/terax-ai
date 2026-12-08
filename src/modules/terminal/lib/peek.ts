import { create } from "zustand";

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
