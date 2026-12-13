import { useAgentRegistry } from "@/modules/agent-list/registryStore";
import { useMemo } from "react";
import { create } from "zustand";
import { ptyIdForLeaf } from "./terminalSessionApi";

const EMPTY: Readonly<Record<string, never>> = {};

/** A sub-agent as the rail shows it. */
export type RailSub = {
  id: string;
  type: string;
  state: "running" | "done";
  startedAt: number;
  endedAt: number | null;
};

/** Card height below which a card shows too little of its feed. */
export const RAIL_CARD_MIN_PX = 132;
export const RAIL_GAP_PX = 8;
export const RAIL_MAX_CARDS = 4;
/** The overflow list: a header plus at most this many rows before it scrolls. */
export const RAIL_LIST_HEADER_PX = 26;
export const RAIL_LIST_ROW_PX = 26;
export const RAIL_LIST_MAX_ROWS = 5;

/** Running sub-agents first, oldest first; then finished ones, newest first. */
export function railOrder(
  subagents: Readonly<
    Record<
      string,
      {
        id: string;
        type: string;
        state: "running" | "done";
        startedAt: number;
        endedAt: number | null;
      }
    >
  >,
): RailSub[] {
  const all = Object.values(subagents).map((sub) => ({
    id: sub.id,
    type: sub.type,
    state: sub.state,
    startedAt: sub.startedAt,
    endedAt: sub.endedAt,
  }));
  const running = all
    .filter((sub) => sub.state === "running")
    .sort((a, b) => a.startedAt - b.startedAt);
  const done = all
    .filter((sub) => sub.state !== "running")
    .sort((a, b) => (b.endedAt ?? 0) - (a.endedAt ?? 0));
  return [...running, ...done];
}

function cardsThatFit(height: number): number {
  const fit = Math.floor(
    (height + RAIL_GAP_PX) / (RAIL_CARD_MIN_PX + RAIL_GAP_PX),
  );
  return Math.max(1, Math.min(RAIL_MAX_CARDS, fit));
}

/**
 * How many full cards a rail of `height` px shows for `count` sub-agents. When
 * they do not all fit, room is kept for the list of the others under the cards.
 */
export function railCapacity(height: number, count: number): number {
  if (count <= 0) return 0;
  const all = cardsThatFit(height);
  if (count <= all) return count;
  const rows = Math.min(RAIL_LIST_MAX_ROWS, count - all + 1);
  return cardsThatFit(
    height - RAIL_LIST_HEADER_PX - rows * RAIL_LIST_ROW_PX - RAIL_GAP_PX,
  );
}

/**
 * Which sub-agents get a card and which go to the list: the ones the user
 * picked from the list first (most recent pick first), then the rest in rail
 * order. Both keep rail order on screen, so cards do not jump around.
 */
export function railLayout(
  subs: readonly RailSub[],
  capacity: number,
  picked: readonly string[],
): { cards: RailSub[]; overflow: RailSub[] } {
  const chosen = new Set<string>();
  const present = new Set(subs.map((sub) => sub.id));
  for (const id of picked) {
    if (chosen.size >= capacity) break;
    if (present.has(id)) chosen.add(id);
  }
  for (const sub of subs) {
    if (chosen.size >= capacity) break;
    chosen.add(sub.id);
  }
  return {
    cards: subs.filter((sub) => chosen.has(sub.id)),
    overflow: subs.filter((sub) => !chosen.has(sub.id)),
  };
}

type RailState = Pick<RailStore, "open" | "focus" | "picked">;

function keepEntries<T>(
  entries: Readonly<Record<number, T>>,
  keep: (leafId: number) => boolean,
): Readonly<Record<number, T>> {
  const kept = Object.entries(entries).filter(([key]) => keep(Number(key)));
  return kept.length === Object.keys(entries).length
    ? entries
    : Object.fromEntries(kept);
}

/**
 * The rail state of the panes `keep` accepts; the rest (closed panes, agents
 * whose sub-agents are gone) forget their rail, so a later batch does not
 * reopen it by itself. Unchanged parts keep their identity.
 */
export function retainRails(
  state: RailState,
  keep: (leafId: number) => boolean,
): RailState {
  return {
    open: keepEntries(state.open, keep),
    focus: keepEntries(state.focus, keep),
    picked: keepEntries(state.picked, keep),
  };
}

type RailStore = {
  /** Panes whose rail the user opened; it shows while they have sub-agents. */
  open: Readonly<Record<number, true>>;
  /** The sub-agent a pane's rail shows alone, full height. */
  focus: Readonly<Record<number, string>>;
  /** Sub-agents picked from the list, most recent first. */
  picked: Readonly<Record<number, readonly string[]>>;
  toggle: (leafId: number) => void;
  /** Opens the rail, optionally with one sub-agent shown alone. */
  show: (leafId: number, subId?: string) => void;
  setFocus: (leafId: number, subId: string | null) => void;
  pick: (leafId: number, subId: string) => void;
  retain: (keep: (leafId: number) => boolean) => void;
};

export const useSubagentRail = create<RailStore>((set) => ({
  open: {},
  focus: {},
  picked: {},
  toggle: (leafId) =>
    set((s) => {
      const open = { ...s.open };
      if (open[leafId]) delete open[leafId];
      else open[leafId] = true;
      return { open };
    }),
  show: (leafId, subId) =>
    set((s) => {
      const focus = { ...s.focus };
      if (subId) focus[leafId] = subId;
      return { open: { ...s.open, [leafId]: true }, focus };
    }),
  setFocus: (leafId, subId) =>
    set((s) => {
      const focus = { ...s.focus };
      if (subId) focus[leafId] = subId;
      else delete focus[leafId];
      return { focus };
    }),
  pick: (leafId, subId) =>
    set((s) => {
      const previous = (s.picked[leafId] ?? []).filter((id) => id !== subId);
      return {
        picked: {
          ...s.picked,
          [leafId]: [subId, ...previous].slice(0, RAIL_MAX_CARDS),
        },
      };
    }),
  retain: (keep) =>
    set((s) => {
      const next = retainRails(s, keep);
      return next.open === s.open &&
        next.focus === s.focus &&
        next.picked === s.picked
        ? s
        : next;
    }),
}));

/** The sub-agents of the agent in a pane, in rail order. */
export function useLeafSubagents(leafId: number): RailSub[] {
  const subagents = useAgentRegistry((s) => {
    const ptyId = ptyIdForLeaf(leafId);
    const agent = ptyId === null ? undefined : s.registry[ptyId];
    return agent && agent.state !== "exited" ? agent.subagents : EMPTY;
  });
  return useMemo(() => railOrder(subagents), [subagents]);
}
