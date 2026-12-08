import {
  type AgentRegistry,
  type AgentSignalEvent,
  waitsOnUser,
} from "@/modules/agents/model";
import { subscribeAgentEvents } from "@/modules/control/agents";
import type { Tab } from "@/modules/tabs";
import {
  leafIdForPty,
  leafIds,
  ptyIdForLeaf,
  subscribeAgentSignals,
  usePeekStore,
} from "@/modules/terminal";
import { leafRevision } from "@/modules/terminal/lib/terminalSessionApi";
import {
  getWindowInactive,
  subscribeWindowInactive,
} from "@/modules/theme/windowActivity";
import { useEffect, useRef } from "react";
import {
  type ActivityTrack,
  NEW_TRACK,
  STARTUP_GRACE_MS,
  stepActivity,
} from "./lib/activity";
import { agentRowState } from "./lib/agentList";
import { useAgentMarks } from "./marksStore";
import { useAgentRegistry } from "./registryStore";

const SIGNAL_KINDS: ReadonlySet<string> = new Set([
  "started",
  "working",
  "attention",
  "finished",
  "exited",
]);

const ACTIVITY_TICK_MS = 1000;

let remoteInputAt = 0;

/**
 * Input that reached a terminal without a key press in this window (the
 * phone's keys, text and scrolls). The screen watchers below treat it like
 * typing, so moving through an agent's menu from the phone is not work.
 */
export function noteRemoteInput(): void {
  remoteInputAt = Date.now();
}

/**
 * Agents without hooks report nothing between start and exit, so their state
 * is read from their terminal: output that keeps changing is work, a still
 * screen is a finished turn. The timer runs only while such an agent exists.
 */
function watchUnhookedAgents(): () => void {
  const tracks = new Map<number, ActivityTrack>();
  let timer: ReturnType<typeof setInterval> | undefined;
  let typedAt = 0;
  const onKey = () => {
    typedAt = Date.now();
  };

  const tick = () => {
    const now = Date.now();
    const typed =
      now - Math.max(typedAt, remoteInputAt) < ACTIVITY_TICK_MS * 1.5;
    const { registry, dispatch } = useAgentRegistry.getState();
    for (const agent of Object.values(registry)) {
      if (agent.provenance === "hook" || agent.state === "exited") {
        tracks.delete(agent.ptyId);
        continue;
      }
      const leafId = leafIdForPty(agent.ptyId);
      const step = stepActivity(
        tracks.get(agent.ptyId) ?? NEW_TRACK,
        leafId === null ? null : leafRevision(leafId),
        typed,
      );
      tracks.set(agent.ptyId, step.track);
      if (now - agent.startedAt < STARTUP_GRACE_MS) continue;
      const kind =
        step.verdict === "working" && agent.state !== "working"
          ? "working"
          : step.verdict === "quiet" && agent.state === "working"
            ? "finished"
            : null;
      if (kind) {
        dispatch({
          type: "signal",
          signal: { id: agent.ptyId, kind },
          at: now,
        });
      }
    }
  };

  const sync = (registry: AgentRegistry) => {
    const needed = Object.values(registry).some(
      (agent) => agent.provenance !== "hook" && agent.state !== "exited",
    );
    if (needed && timer === undefined) {
      timer = setInterval(tick, ACTIVITY_TICK_MS);
      window.addEventListener("keydown", onKey, true);
    } else if (!needed && timer !== undefined) {
      clearInterval(timer);
      timer = undefined;
      tracks.clear();
      window.removeEventListener("keydown", onKey, true);
    }
  };
  sync(useAgentRegistry.getState().registry);
  const stop = useAgentRegistry.subscribe((state, prev) => {
    if (state.registry !== prev.registry) sync(state.registry);
  });
  return () => {
    stop();
    if (timer !== undefined) clearInterval(timer);
    window.removeEventListener("keydown", onKey, true);
  };
}

const ANSWER_TICK_MS = 300;

/**
 * A hooked agent says nothing after the user answers its question or approval
 * at its own prompt (only Terax's own answers are reported), so it would read
 * as waiting until the turn ends. While one waits, its screen is checked every
 * 300 ms: a still prompt stays waiting, output that keeps changing for three
 * ticks (about a second, Claude's spinner) means it got its answer. Ticks with
 * a key press count for neither, so moving through a menu is not an answer.
 */
function watchAnswers(): () => void {
  const tracks = new Map<number, { since: number; track: ActivityTrack }>();
  let timer: ReturnType<typeof setInterval> | undefined;
  let typedAt = 0;
  const onKey = () => {
    typedAt = Date.now();
  };

  const tick = () => {
    const now = Date.now();
    const typed = now - Math.max(typedAt, remoteInputAt) < ANSWER_TICK_MS * 1.5;
    const { registry, dispatch } = useAgentRegistry.getState();
    for (const agent of Object.values(registry)) {
      if (agent.provenance !== "hook" || !waitsOnUser(agent)) continue;
      const leafId = leafIdForPty(agent.ptyId);
      const previous = tracks.get(agent.ptyId);
      const step = stepActivity(
        previous?.since === agent.stateSince ? previous.track : NEW_TRACK,
        leafId === null ? null : leafRevision(leafId),
        typed,
      );
      tracks.set(agent.ptyId, { since: agent.stateSince, track: step.track });
      if (step.verdict === "working") {
        dispatch({ type: "answered", ptyId: agent.ptyId, at: now });
      }
    }
  };

  const sync = (registry: AgentRegistry) => {
    const waiting = Object.values(registry).filter(
      (agent) => agent.provenance === "hook" && waitsOnUser(agent),
    );
    for (const ptyId of tracks.keys()) {
      if (!waiting.some((agent) => agent.ptyId === ptyId)) tracks.delete(ptyId);
    }
    if (waiting.length && timer === undefined) {
      timer = setInterval(tick, ANSWER_TICK_MS);
      window.addEventListener("keydown", onKey, true);
    } else if (!waiting.length && timer !== undefined) {
      clearInterval(timer);
      timer = undefined;
      window.removeEventListener("keydown", onKey, true);
    }
  };
  sync(useAgentRegistry.getState().registry);
  const stop = useAgentRegistry.subscribe((state, prev) => {
    if (state.registry !== prev.registry) sync(state.registry);
  });
  return () => {
    stop();
    if (timer !== undefined) clearInterval(timer);
    window.removeEventListener("keydown", onKey, true);
  };
}

/** Marks the finished turns of these panes as seen, from any device. */
export function acknowledgeLeaves(leafIds: Iterable<number>): void {
  const { dispatch } = useAgentRegistry.getState();
  for (const leafId of leafIds) {
    const ptyId = ptyIdForLeaf(leafId);
    if (ptyId !== null) {
      dispatch({ type: "acknowledge", ptyId, at: Date.now() });
    }
  }
}

/** The panes on screen in a window that is in front: the shown tab's, and a peeked one. */
function watchedLeaves(tabs: readonly Tab[], activeId: number): number[] {
  if (getWindowInactive()) return [];
  const tab = tabs.find((t) => t.id === activeId);
  const shown = tab?.kind === "terminal" ? leafIds(tab.paneTree) : [];
  const peeked = usePeekStore.getState().leafId;
  return peeked === null ? shown : [...shown, peeked];
}

/** An unread mark stands for a seen, finished turn; any new state ends it. */
function dropStaleUnread(): () => void {
  return useAgentRegistry.subscribe((state, prev) => {
    if (state.registry === prev.registry) return;
    const { unread, clearUnread } = useAgentMarks.getState();
    const stale: number[] = [];
    for (const agent of Object.values(state.registry)) {
      const leafId = leafIdForPty(agent.ptyId);
      if (leafId === null || !(leafId in unread)) continue;
      if (agentRowState(agent.state, agent.waitingReason) !== "idle") {
        stale.push(leafId);
      }
    }
    if (stale.length) clearUnread(stale);
  });
}

/**
 * Feeds agent hooks and detector signals into the agent model and tells it
 * what the user has seen: a turn that ended is done until its pane is looked
 * at, which means the window is in front and the agent's tab is the one shown.
 */
export function AgentStateBridge({
  tabs,
  activeId,
}: {
  tabs: Tab[];
  activeId: number;
}) {
  const ctx = useRef({ tabs, activeId });
  ctx.current = { tabs, activeId };

  useEffect(() => {
    const seeIfWatched = (ptyId: number) => {
      const leafId = leafIdForPty(ptyId);
      if (leafId === null) return;
      const { tabs, activeId } = ctx.current;
      if (!watchedLeaves(tabs, activeId).includes(leafId)) return;
      useAgentRegistry
        .getState()
        .dispatch({ type: "acknowledge", ptyId, at: Date.now() });
    };
    const stopSignals = subscribeAgentSignals((signal) => {
      if (!SIGNAL_KINDS.has(signal.kind)) return;
      useAgentRegistry.getState().dispatch({
        type: "signal",
        signal: signal as AgentSignalEvent,
        at: Date.now(),
      });
      seeIfWatched(signal.id);
    });
    const stopEvents = subscribeAgentEvents((event) => {
      useAgentRegistry.getState().dispatch({ type: "hook", event });
      seeIfWatched(event.ptyId);
    });
    return () => {
      stopSignals();
      stopEvents();
    };
  }, []);

  useEffect(watchUnhookedAgents, []);
  useEffect(watchAnswers, []);
  useEffect(dropStaleUnread, []);

  // An agent whose pane closed reports nothing more; it goes with the pane.
  useEffect(() => {
    const open = new Set(
      tabs.flatMap((t) => (t.kind === "terminal" ? leafIds(t.paneTree) : [])),
    );
    useAgentMarks.getState().prune(open);
    const { registry, dispatch } = useAgentRegistry.getState();
    for (const key of Object.keys(registry)) {
      const ptyId = Number(key);
      const leafId = leafIdForPty(ptyId);
      if (leafId === null || !open.has(leafId)) {
        dispatch({ type: "remove", ptyId });
      }
    }
  }, [tabs]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: the active tab is what makes panes watched
  useEffect(() => {
    // Visiting a pane also reads it; a mark made while looking lasts until the next visit.
    const look = () => {
      const { tabs, activeId } = ctx.current;
      const watched = watchedLeaves(tabs, activeId);
      acknowledgeLeaves(watched);
      useAgentMarks.getState().clearUnread(watched);
    };
    look();
    const stopWindow = subscribeWindowInactive(look);
    const stopPeek = usePeekStore.subscribe((state, prev) => {
      if (state.leafId !== prev.leafId && state.leafId !== null) look();
    });
    return () => {
      stopWindow();
      stopPeek();
    };
  }, [activeId]);

  return null;
}
