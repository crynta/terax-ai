import {
  type AgentRegistry,
  type AgentSignalEvent,
  expiringSubagents,
  nextSubagentExpiry,
  SUBAGENT_STALE_MS,
} from "@/modules/agents/model";
import { subscribeAgentEvents } from "@/modules/control/agents";
import type { Tab } from "@/modules/tabs";
import {
  leafIdForPty,
  leafIds,
  leavesOnScreen,
  ptyIdForLeaf,
  subscribeAgentSignals,
  usePaneZoomStore,
  usePeekStore,
} from "@/modules/terminal";
import { useBoardTilesStore } from "@/modules/terminal/lib/boardTiles";
import { useSubagentRail } from "@/modules/terminal/lib/subagentRail";
import {
  leafRevision,
  leafScreen,
} from "@/modules/terminal/lib/terminalSessionApi";
import {
  getWindowInactive,
  subscribeWindowInactive,
} from "@/modules/theme/windowActivity";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef } from "react";
import {
  type ActivityTrack,
  NEW_TRACK,
  STARTUP_GRACE_MS,
  stepActivity,
  answerWatch,
  promptRevision,
  PROMPT_ROWS,
} from "./lib/activity";
import { agentRowState } from "./lib/agentList";
import {
  type ActivityRequest,
  activityEvents,
  activityRequests,
} from "./lib/subagentLiveness";
import { useAgentMarks } from "./marksStore";
import { stalePtys, useAgentRegistry } from "./registryStore";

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
 * `onChange` hears of each state this sets, so a turn that ends on screen is seen.
 */
export function watchUnhookedAgents(
  onChange: (ptyId: number) => void,
): () => void {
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
        onChange(agent.ptyId);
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
 * While a sub-agent runs only the rows holding the question are compared
 * (`answerWatch`), read only when the terminal changed.
 */
function watchAnswers(): () => void {
  const tracks = new Map<
    number,
    {
      since: number;
      mode: "screen" | "prompt";
      track: ActivityTrack;
      seen: number | null;
      prompt: number | null;
    }
  >();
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
      const mode = answerWatch(agent);
      if (!mode) continue;
      const leafId = leafIdForPty(agent.ptyId);
      const kept = tracks.get(agent.ptyId);
      const previous =
        kept?.since === agent.stateSince && kept.mode === mode
          ? kept
          : undefined;
      const revision = leafId === null ? null : leafRevision(leafId);
      let prompt = previous?.prompt ?? null;
      if (mode === "prompt" && leafId !== null && revision !== null) {
        if (revision !== previous?.seen || prompt === null) {
          const screen = leafScreen(leafId, PROMPT_ROWS * 4);
          prompt = screen ? promptRevision(screen.text) : null;
        }
      }
      const step = stepActivity(
        previous?.track ?? NEW_TRACK,
        mode === "prompt" ? prompt : revision,
        typed,
      );
      tracks.set(agent.ptyId, {
        since: agent.stateSince,
        mode,
        track: step.track,
        seen: revision,
        prompt,
      });
      if (step.verdict === "working") {
        dispatch({ type: "answered", ptyId: agent.ptyId, at: now });
      }
    }
  };

  const sync = (registry: AgentRegistry) => {
    const waiting = Object.values(registry).filter(
      (agent) => answerWatch(agent) !== null,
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

/**
 * Sub-agents that never report their end are dropped by the model once their
 * bound passes; one timer waits for the earliest, only while one could expire.
 * Before letting any go it asks native when each one last wrote its own
 * transcript, so one still working (a long background agent) stays and the
 * timer waits again; one silent, without a transcript or unreadable expires.
 */
export const ACTIVITY_LOOK_TIMEOUT_MS = 10_000;
export const ACTIVITY_LOOK_RETRY_MS = 60_000;
const TIMED_OUT = Symbol("timed out");

function withTimeout<T>(
  promise: Promise<T>,
  ms: number,
): Promise<T | typeof TIMED_OUT> {
  let timeout: ReturnType<typeof setTimeout> | undefined;
  return Promise.race([
    promise,
    new Promise<typeof TIMED_OUT>((resolve) => {
      timeout = setTimeout(() => resolve(TIMED_OUT), ms);
    }),
  ]).finally(() => clearTimeout(timeout));
}

export function expireSubagents(): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let checking = false;
  let live = true;
  let retryAt = 0;
  const arm = (registry: AgentRegistry) => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    if (checking || !live) return;
    const next = nextSubagentExpiry(registry);
    if (next === null) return;
    const expiry = Math.max(next, retryAt);
    const delay = Math.min(Math.max(0, expiry - Date.now()), 2 ** 31 - 1);
    timer = setTimeout(() => {
      timer = undefined;
      void check();
    }, delay);
  };
  // A look that has not answered yet, by terminal: never asked twice at once.
  const asking = new Map<
    number,
    { call: Promise<unknown>; since: number; ids: Set<string> }
  >();
  const look = (request: ActivityRequest): Promise<unknown> => {
    const call = invoke<unknown>("agent_subagent_activity", {
      pane: request.pane,
      ids: request.ids,
    })
      .then((reply) => {
        if (live) {
          const { dispatch } = useAgentRegistry.getState();
          for (const event of activityEvents(request, reply, Date.now())) {
            dispatch(event);
          }
        }
      })
      .catch(() => {});
    return call;
  };
  const check = async () => {
    checking = true;
    // Only what is due now was looked at, so only that may expire.
    const at = Date.now();
    const hold = new Set<number>();
    try {
      const requests = activityRequests(
        expiringSubagents(useAgentRegistry.getState().registry, at),
      );
      const byPty = new Map<number, ActivityRequest[]>();
      for (const request of requests) {
        byPty.set(request.ptyId, [
          ...(byPty.get(request.ptyId) ?? []),
          request,
        ]);
      }
      await Promise.all(
        [...byPty].map(async ([ptyId, list]) => {
          let entry = asking.get(ptyId);
          if (!entry) {
            const call = Promise.all(list.map(look)).finally(() => {
              asking.delete(ptyId);
            });
            const ids = new Set(list.flatMap((request) => request.ids));
            entry = { call, since: Date.now(), ids };
            asking.set(ptyId, entry);
          }
          // A look still out from before answers only for what it asked about.
          const covered = entry.ids;
          if (
            list.some((request) => request.ids.some((id) => !covered.has(id)))
          ) {
            hold.add(ptyId);
          }
          // A look that does not answer (a hung disk) says nothing either way:
          // that terminal's sub-agents wait, the others go on, and one silent
          // for a whole bound counts as failed.
          const answer = await withTimeout(
            entry.call,
            ACTIVITY_LOOK_TIMEOUT_MS,
          );
          if (
            answer === TIMED_OUT &&
            Date.now() - entry.since < SUBAGENT_STALE_MS
          ) {
            hold.add(ptyId);
          }
        }),
      );
      if (!live) return;
      retryAt = hold.size ? Date.now() + ACTIVITY_LOOK_RETRY_MS : 0;
      useAgentRegistry
        .getState()
        .dispatch({ type: "expire-subagents", at, hold: [...hold] });
    } finally {
      checking = false;
      arm(useAgentRegistry.getState().registry);
    }
  };
  arm(useAgentRegistry.getState().registry);
  const stop = useAgentRegistry.subscribe((state, prev) => {
    if (state.registry !== prev.registry) arm(state.registry);
  });
  return () => {
    live = false;
    stop();
    if (timer !== undefined) clearTimeout(timer);
  };
}

/** The panes on screen, when the window is in front. */
function watchedLeaves(onScreen: readonly number[]): readonly number[] {
  return getWindowInactive() ? [] : onScreen;
}

function openLeaves(tabs: readonly Tab[]): Set<number> {
  return new Set(
    tabs.flatMap((t) => (t.kind === "terminal" ? leafIds(t.paneTree) : [])),
  );
}

/**
 * Drops what belongs to terminals that are gone: agents whose pane closed or
 * holds another PTY now (a respawn), and sub-agent rails of closed panes or
 * of agents without sub-agents left, so a later batch does not reopen one.
 */
function pruneGone(open: ReadonlySet<number>): void {
  const { registry, dispatch } = useAgentRegistry.getState();
  for (const ptyId of stalePtys(registry, leafIdForPty, open)) {
    dispatch({ type: "remove", ptyId });
  }
  const current = useAgentRegistry.getState().registry;
  useSubagentRail.getState().retain((leafId) => {
    if (!open.has(leafId)) return false;
    const ptyId = ptyIdForLeaf(leafId);
    const agent = ptyId === null ? undefined : current[ptyId];
    return (
      agent !== undefined &&
      agent.state !== "exited" &&
      Object.keys(agent.subagents).length > 0
    );
  });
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
  const peekLeaf = usePeekStore((s) => s.leafId);
  const zoomed = usePaneZoomStore((s) => s.zoomed);
  const boardVisible = useBoardTilesStore((s) => s.visible);
  const onScreen = useMemo(
    () => leavesOnScreen(tabs, activeId, peekLeaf, zoomed, boardVisible),
    [tabs, activeId, peekLeaf, zoomed, boardVisible],
  );
  const onScreenKey = onScreen.join(",");
  const ctx = useRef({ tabs, onScreen });
  ctx.current = { tabs, onScreen };

  const seeIfWatched = useRef((ptyId: number) => {
    const leafId = leafIdForPty(ptyId);
    if (
      leafId === null ||
      !watchedLeaves(ctx.current.onScreen).includes(leafId)
    )
      return;
    useAgentRegistry
      .getState()
      .dispatch({ type: "acknowledge", ptyId, at: Date.now() });
  }).current;

  useEffect(() => {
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
  }, [seeIfWatched]);

  useEffect(() => watchUnhookedAgents(seeIfWatched), [seeIfWatched]);
  useEffect(watchAnswers, []);
  useEffect(dropStaleUnread, []);
  useEffect(expireSubagents, []);

  // An agent whose pane closed or got a new PTY reports nothing more; it goes
  // with the pane. A respawn changes no tab, so registry changes check too.
  useEffect(() => {
    const open = openLeaves(tabs);
    useAgentMarks.getState().prune(open);
    pruneGone(open);
  }, [tabs]);
  useEffect(() => {
    let queued = false;
    let live = true;
    const stop = useAgentRegistry.subscribe((state, prev) => {
      if (state.registry === prev.registry || queued) return;
      // After every listener heard of this change, not in the middle of it.
      queued = true;
      queueMicrotask(() => {
        queued = false;
        if (live) pruneGone(openLeaves(ctx.current.tabs));
      });
    });
    return () => {
      live = false;
      stop();
    };
  }, []);

  // biome-ignore lint/correctness/useExhaustiveDependencies: what is on screen is what makes panes watched
  useEffect(() => {
    // Visiting a pane also reads it; a mark made while looking lasts until the next visit.
    const look = () => {
      const leaves = watchedLeaves(ctx.current.onScreen);
      acknowledgeLeaves(leaves);
      useAgentMarks.getState().clearUnread(leaves);
    };
    look();
    return subscribeWindowInactive(look);
  }, [onScreenKey]);

  return null;
}
