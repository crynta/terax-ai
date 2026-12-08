import { create } from "zustand";

/**
 * What the user set on agents by pane: pinned to the top of the list, or marked
 * unread (a finished turn shown as Done again until the pane is next visited).
 * Both end with the pane, like Herdr's pins, so nothing is persisted.
 */
type MarksStore = {
  /** Pinned panes and when they were pinned. */
  pinned: Readonly<Record<number, number>>;
  /** Panes marked unread and when. */
  unread: Readonly<Record<number, number>>;
  togglePin: (leafId: number) => void;
  markUnread: (leafId: number) => void;
  clearUnread: (leafIds: Iterable<number>) => void;
  /** Drops marks of panes that are gone. */
  prune: (open: ReadonlySet<number>) => void;
};

function without(
  record: Readonly<Record<number, number>>,
  drop: (leafId: number) => boolean,
): Readonly<Record<number, number>> {
  let next: Record<number, number> | null = null;
  for (const key of Object.keys(record)) {
    const leafId = Number(key);
    if (!drop(leafId)) continue;
    next ??= { ...record };
    delete next[leafId];
  }
  return next ?? record;
}

export const useAgentMarks = create<MarksStore>((set) => ({
  pinned: {},
  unread: {},
  togglePin: (leafId) =>
    set((s) =>
      leafId in s.pinned
        ? { pinned: without(s.pinned, (id) => id === leafId) }
        : { pinned: { ...s.pinned, [leafId]: Date.now() } },
    ),
  markUnread: (leafId) =>
    set((s) => ({ unread: { ...s.unread, [leafId]: Date.now() } })),
  clearUnread: (leafIds) =>
    set((s) => {
      const drop = new Set(leafIds);
      const unread = without(s.unread, (id) => drop.has(id));
      return unread === s.unread ? s : { unread };
    }),
  prune: (open) =>
    set((s) => {
      const pinned = without(s.pinned, (id) => !open.has(id));
      const unread = without(s.unread, (id) => !open.has(id));
      return pinned === s.pinned && unread === s.unread
        ? s
        : { pinned, unread };
    }),
}));
