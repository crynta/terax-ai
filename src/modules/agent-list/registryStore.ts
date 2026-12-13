import {
  type AgentModelEvent,
  type AgentRegistry,
  emptyRegistry,
  reduceAgents,
} from "@/modules/agents/model";
import { create } from "zustand";
import type { ListAgent } from "./lib/agentList";

type RegistryStore = {
  /** Tracked agents by PTY. */
  registry: AgentRegistry;
  dispatch: (event: AgentModelEvent) => void;
};

type TurnSeenListener = (ptyId: number) => void;
const turnSeenListeners = new Set<TurnSeenListener>();

/**
 * Calls `listener` with the PTY of each finished turn the user has just seen
 * (an `acknowledge` that moved a done or failed agent to idle), never for a
 * turn that ended any other way.
 */
export function subscribeTurnSeen(listener: TurnSeenListener): () => void {
  turnSeenListeners.add(listener);
  return () => {
    turnSeenListeners.delete(listener);
  };
}

export const useAgentRegistry = create<RegistryStore>((set, get) => ({
  registry: emptyRegistry,
  dispatch: (event) => {
    const before = get().registry;
    const registry = reduceAgents(before, event);
    if (registry === before) return;
    set({ registry });
    if (event.type !== "acknowledge") return;
    for (const listener of turnSeenListeners) listener(event.ptyId);
  },
}));

/** The registry keyed by pane; agents whose terminal has no pane are left out. */
export function agentsByLeaf(
  registry: AgentRegistry,
  leafOf: (ptyId: number) => number | null,
): Record<number, ListAgent> {
  const byLeaf: Record<number, ListAgent> = {};
  for (const agent of Object.values(registry)) {
    const leafId = leafOf(agent.ptyId);
    if (leafId !== null) byLeaf[leafId] = agent;
  }
  return byLeaf;
}

/**
 * Agents whose terminal is gone: no pane holds their PTY any more (the pane
 * closed, or it was respawned with a new PTY), or their pane is not among the
 * `open` ones.
 */
export function stalePtys(
  registry: AgentRegistry,
  leafOf: (ptyId: number) => number | null,
  open: ReadonlySet<number>,
): number[] {
  const stale: number[] = [];
  for (const key of Object.keys(registry)) {
    const ptyId = Number(key);
    const leafId = leafOf(ptyId);
    if (leafId === null || !open.has(leafId)) stale.push(ptyId);
  }
  return stale;
}
