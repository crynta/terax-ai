import { create } from "zustand";

export type PaneFlashTone = "input" | "running" | "done" | "neutral";

type PaneFlash = { tone: PaneFlashTone; key: number };

type PaneFlashState = {
  flashes: Record<number, PaneFlash>;
  flash: (leafId: number, tone: PaneFlashTone) => void;
  clear: (leafId: number, key: number) => void;
};

let nextKey = 1;

/** A short highlight drawn over one pane; a repeat restarts it. */
export const usePaneFlashStore = create<PaneFlashState>((set) => ({
  flashes: {},
  flash: (leafId, tone) =>
    set((s) => ({
      flashes: { ...s.flashes, [leafId]: { tone, key: nextKey++ } },
    })),
  clear: (leafId, key) =>
    set((s) => {
      if (s.flashes[leafId]?.key !== key) return s;
      const flashes = { ...s.flashes };
      delete flashes[leafId];
      return { flashes };
    }),
}));

export function flashPane(leafId: number, tone: PaneFlashTone): void {
  usePaneFlashStore.getState().flash(leafId, tone);
}
