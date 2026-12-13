import type {
  Agent,
  AgentHookEvent,
  AgentModelEvent,
  AgentRegistry,
  AgentSignalEvent,
  AgentState,
  CurrentTool,
  HookEventKind,
  PendingPermission,
  Provenance,
  SubagentSummary,
  ToolInfo,
  WaitingReason,
} from "./types";

export const emptyRegistry: AgentRegistry = {};

// Hooks come from a process Terax does not control, so every collection that
// grows with them is bounded.
const MAX_RUNNING_TOOLS = 64;
const MAX_PENDING_PERMISSIONS = 8;
const MAX_SUBAGENTS = 64;

/**
 * A running sub-agent counts as ended without saying so once its agent's own
 * turn is over and, for this long, its batch has shown no start or stop and
 * its own transcript has not been seen written (the bridge looks at the file
 * before letting one go). Generous because Claude's background agents run on
 * after the turn and report nothing until they end.
 */
export const SUBAGENT_STALE_MS = 60 * 60_000;

const NEEDS_YOU: ReadonlySet<AgentState> = new Set([
  "needs-approval",
  "needs-input",
  "error",
  "done",
]);

/** The agent is mid-run, so tool activity says it is working. */
const ACTIVE: ReadonlySet<AgentState> = new Set([
  "starting",
  "working",
  "needs-approval",
  "needs-input",
]);

/** Hooks that prove an agent is running, even before a process signal. */
const CREATES: ReadonlySet<HookEventKind> = new Set([
  "session-start",
  "prompt",
  "permission-request",
  "notification",
  "stop",
  "stop-failure",
]);

/** Hooks that start a fresh run in a terminal whose agent already exited. */
const REVIVES: ReadonlySet<HookEventKind> = new Set([
  "session-start",
  "prompt",
  "permission-request",
  "stop",
  "stop-failure",
]);

const INFORMATIONAL_NOTIFICATIONS: ReadonlySet<string> = new Set([
  "auth_success",
  "elicitation_complete",
  "elicitation_response",
  "agent_completed",
  "quota_auto_resume_fired",
  "quota_auto_resume_stale",
  "quota_auto_resume_disabled",
  "plugin_notification",
]);

type Effect = { state: AgentState; reason: WaitingReason };

/** What a notification asks of the user, or null when it is only information. */
export function notificationEffect(type: string | undefined): Effect | null {
  switch (type) {
    case "permission_prompt":
    case "ToolPermission":
      return { state: "needs-approval", reason: "permission" };
    case "idle_prompt":
      return { state: "needs-input", reason: "idle" };
    case "elicitation_dialog":
    case "elicitation_url_dialog":
      return { state: "needs-input", reason: "elicitation" };
    case "agent_needs_input":
      return { state: "needs-input", reason: "input" };
    default:
      if (type !== undefined && INFORMATIONAL_NOTIFICATIONS.has(type)) {
        return null;
      }
      return { state: "needs-input", reason: "attention" };
  }
}

export function needsYou(state: AgentState): boolean {
  return NEEDS_YOU.has(state);
}

const PROVENANCE_RANK: Record<Provenance, number> = {
  process: 0,
  osc: 1,
  hook: 2,
};

function strongest(a: Provenance, b: Provenance): Provenance {
  return PROVENANCE_RANK[a] >= PROVENANCE_RANK[b] ? a : b;
}

function create(
  ptyId: number,
  paneId: number | null,
  agent: string,
  provenance: Provenance,
  state: AgentState,
  at: number,
): Agent {
  return {
    ptyId,
    paneId,
    agent,
    state,
    waitingReason: null,
    sessionId: null,
    transcriptPath: null,
    cwd: null,
    lastMessage: null,
    lastPrompt: null,
    currentTool: null,
    runningTools: {},
    subagents: {},
    pendingPermissions: [],
    turn: 0,
    provenance,
    startedAt: at,
    updatedAt: at,
    stateSince: at,
    attentionSince: null,
  };
}

function setState(
  agent: Agent,
  state: AgentState,
  reason: WaitingReason | null,
  at: number,
): Agent {
  return {
    ...agent,
    state,
    waitingReason: reason,
    stateSince: agent.state === state ? agent.stateSince : at,
    attentionSince: NEEDS_YOU.has(state) ? (agent.attentionSince ?? at) : null,
    updatedAt: at,
  };
}

/**
 * The agent's own turn is over: it finished, failed, was interrupted, or sits
 * at its prompt with only Claude's idle reminder.
 */
function turnOver(agent: Pick<Agent, "state" | "waitingReason">): boolean {
  return (
    agent.state === "idle" ||
    agent.state === "done" ||
    agent.state === "error" ||
    (agent.state === "needs-input" && agent.waitingReason === "idle")
  );
}

/** When the newest sub-agent of the batch started or ended. */
function batchActivity(subagents: Agent["subagents"]): number {
  let last = Number.NEGATIVE_INFINITY;
  for (const sub of Object.values(subagents)) {
    last = Math.max(last, sub.startedAt, sub.endedAt ?? sub.startedAt);
  }
  return last;
}

/** Whether this agent's running sub-agents could expire: none keeps a foreground one alive. */
function canExpire(agent: Agent): boolean {
  return agent.state !== "exited" && turnOver(agent);
}

/** When one running sub-agent counts as gone, from its batch and its own transcript. */
function expiryOf(sub: SubagentSummary, batch: number): number {
  return (
    Math.max(batch, sub.activeAt ?? Number.NEGATIVE_INFINITY) +
    SUBAGENT_STALE_MS
  );
}

/**
 * When the first running sub-agent of this agent counts as gone (see
 * `SUBAGENT_STALE_MS`), or null when none could expire: none runs, or the
 * agent's own turn is still going.
 */
export function subagentExpiry(agent: Agent): number | null {
  if (!canExpire(agent)) return null;
  const batch = batchActivity(agent.subagents);
  let first: number | null = null;
  for (const sub of Object.values(agent.subagents)) {
    if (sub.state !== "running") continue;
    const expiry = expiryOf(sub, batch);
    if (first === null || expiry < first) first = expiry;
  }
  return first;
}

/** Ends the running sub-agents that can no longer be running at `at`, marked `expired`. */
function expireSubagents(agent: Agent, at: number): Agent {
  if (!canExpire(agent)) return agent;
  const batch = batchActivity(agent.subagents);
  let changed = false;
  const subagents = Object.fromEntries(
    Object.entries(agent.subagents).map(([id, sub]) => {
      if (sub.state !== "running" || at < expiryOf(sub, batch)) {
        return [id, sub];
      }
      changed = true;
      return [
        id,
        { ...sub, state: "done" as const, endedAt: at, expired: true },
      ];
    }),
  );
  return changed ? { ...agent, subagents } : agent;
}

/** The earliest moment some sub-agent of the registry expires, or null. */
export function nextSubagentExpiry(registry: AgentRegistry): number | null {
  let next: number | null = null;
  for (const agent of Object.values(registry)) {
    const expiry = subagentExpiry(agent);
    if (expiry !== null && (next === null || expiry < next)) next = expiry;
  }
  return next;
}

export type ExpiringSubagents = {
  ptyId: number;
  paneId: number | null;
  ids: string[];
};

/**
 * The running sub-agents that would expire at `at`, by agent, so their
 * transcripts can be looked at first: one written within the bound is alive.
 */
export function expiringSubagents(
  registry: AgentRegistry,
  at: number,
): ExpiringSubagents[] {
  const result: ExpiringSubagents[] = [];
  for (const agent of Object.values(registry)) {
    if (!canExpire(agent)) continue;
    const batch = batchActivity(agent.subagents);
    const ids = Object.values(agent.subagents)
      .filter((sub) => sub.state === "running" && at >= expiryOf(sub, batch))
      .map((sub) => sub.id);
    if (ids.length) {
      result.push({ ptyId: agent.ptyId, paneId: agent.paneId, ids });
    }
  }
  return result;
}

/** Records a sign of life from a running sub-agent's own transcript. */
function subagentActivity(agent: Agent, id: string, at: number): Agent {
  const sub = agent.subagents[id];
  if (
    agent.state === "exited" ||
    sub?.state !== "running" ||
    !Number.isFinite(at) ||
    at <= (sub.activeAt ?? Number.NEGATIVE_INFINITY)
  ) {
    return agent;
  }
  return {
    ...agent,
    subagents: { ...agent.subagents, [id]: { ...sub, activeAt: at } },
  };
}

/** Blocked on an answer from the user (not merely sitting at its prompt). */
export function waitsOnUser(
  agent: Pick<Agent, "state" | "waitingReason">,
): boolean {
  return (
    agent.state === "needs-approval" ||
    (agent.state === "needs-input" && agent.waitingReason !== "idle")
  );
}

/**
 * The agent with its tools and approvals settled. Sub-agents can outlive the
 * turn that started them (Claude's background agents keep running after it
 * stops), so a turn's end keeps them all, a new prompt keeps a batch that is
 * still running, and only the session ending or restarting drops every one.
 */
/**
 * On a new prompt: a batch with one still running stays whole (Claude reports
 * a finished background agent to itself as a new message, which must not drop
 * it from its batch); a batch that has ended is cleared.
 */
function keepBatch(subagents: Agent["subagents"]): Agent["subagents"] {
  const running = Object.values(subagents).some(
    (sub) => sub.state === "running",
  );
  return running ? subagents : {};
}

function quiet(
  agent: Agent,
  subagents: "all" | "running" | "none" = "all",
): Agent {
  return {
    ...agent,
    currentTool: null,
    runningTools: {},
    pendingPermissions: [],
    subagents:
      subagents === "all"
        ? agent.subagents
        : subagents === "none"
          ? {}
          : keepBatch(agent.subagents),
  };
}

function toolKey(tool: ToolInfo): string {
  return tool.id ?? `${tool.name}\u0000${tool.inputPreview}`;
}

/** The running entry a tool end belongs to, matching by id and then by call. */
function runningKey(
  running: Readonly<Record<string, CurrentTool>>,
  tool: ToolInfo,
): string | null {
  const direct = toolKey(tool);
  if (direct in running) return direct;
  // Two different known ids are two calls, even with identical input; the call
  // fallback is only for a side that never learned an id.
  const match = Object.entries(running).find(
    ([, entry]) =>
      (entry.id === null || tool.id === undefined) &&
      entry.name === tool.name &&
      entry.inputPreview === tool.inputPreview,
  );
  return match ? match[0] : null;
}

/** Keeps the newest `limit` entries by start time. */
function newest<T extends { startedAt: number }>(
  entries: Readonly<Record<string, T>>,
  limit: number,
): Readonly<Record<string, T>> {
  const keys = Object.keys(entries);
  if (keys.length <= limit) return entries;
  const kept = keys
    .sort((a, b) => (entries[b]?.startedAt ?? 0) - (entries[a]?.startedAt ?? 0))
    .slice(0, limit);
  return Object.fromEntries(
    kept.flatMap((key) => (entries[key] ? [[key, entries[key]]] : [])),
  );
}

function latest(
  running: Readonly<Record<string, CurrentTool>>,
): CurrentTool | null {
  let best: CurrentTool | null = null;
  for (const entry of Object.values(running)) {
    if (!best || entry.startedAt >= best.startedAt) best = entry;
  }
  return best;
}

/** Adds a request, replacing the same one; keeps the newest few. */
function addPermission(
  pending: readonly PendingPermission[],
  request: PendingPermission,
): readonly PendingPermission[] {
  const same = (other: PendingPermission) =>
    request.requestId !== null
      ? other.requestId === request.requestId
      : other.requestId === null &&
        other.tool === request.tool &&
        other.inputPreview === request.inputPreview;
  return [...pending.filter((other) => !same(other)), request].slice(
    -MAX_PENDING_PERMISSIONS,
  );
}

function put(registry: AgentRegistry, agent: Agent): AgentRegistry {
  return { ...registry, [agent.ptyId]: agent };
}

export function reduceAgents(
  registry: AgentRegistry,
  event: AgentModelEvent,
): AgentRegistry {
  switch (event.type) {
    case "hook":
      return reduceHook(registry, event.event);
    case "signal":
      return reduceSignal(registry, event.signal, event.at);
    case "acknowledge": {
      const agent = registry[event.ptyId];
      if (!agent || (agent.state !== "done" && agent.state !== "error")) {
        return registry;
      }
      return put(registry, setState(agent, "idle", null, event.at));
    }
    case "answered": {
      // Only a question or approval the agent waits on; an idle prompt is not one.
      const agent = registry[event.ptyId];
      if (!agent || !waitsOnUser(agent)) return registry;
      return put(registry, {
        ...setState(agent, "working", null, event.at),
        pendingPermissions: [],
      });
    }
    case "subagent-activity": {
      const agent = registry[event.ptyId];
      if (!agent) return registry;
      const next = subagentActivity(agent, event.id, event.at);
      return next === agent ? registry : put(registry, next);
    }
    case "expire-subagents": {
      let next = registry;
      for (const agent of Object.values(registry)) {
        if (event.hold?.includes(agent.ptyId)) continue;
        const settled = expireSubagents(agent, event.at);
        if (settled !== agent) next = put(next, settled);
      }
      return next;
    }
    case "remove": {
      if (!(event.ptyId in registry)) return registry;
      const next = { ...registry };
      delete next[event.ptyId];
      return next;
    }
  }
}

function reduceSignal(
  registry: AgentRegistry,
  signal: AgentSignalEvent,
  at: number,
): AgentRegistry {
  const current = registry[signal.id];
  switch (signal.kind) {
    case "started": {
      if (current && current.state !== "exited") {
        const name = signal.agent;
        return name && current.agent === "agent"
          ? put(registry, { ...current, agent: name })
          : registry;
      }
      return put(
        registry,
        create(
          signal.id,
          current?.paneId ?? null,
          signal.agent ?? "agent",
          "process",
          "starting",
          at,
        ),
      );
    }
    case "exited": {
      if (!current || current.state === "exited") return registry;
      const exited = setState(quiet(current, "none"), "exited", null, at);
      return put(registry, exited);
    }
    case "working":
    case "attention":
    case "finished": {
      // A hooked agent reports its own state; OSC hints would only repeat it.
      if (!current || current.state === "exited") return registry;
      if (current.provenance === "hook") return registry;
      const provenance = strongest(current.provenance, "osc");
      let next: Agent;
      if (signal.kind === "working") {
        next = setState(current, "working", null, at);
      } else if (signal.kind === "attention") {
        next = setState(current, "needs-input", "attention", at);
      } else {
        next = setState(quiet(current), "done", null, at);
      }
      return put(registry, { ...next, provenance });
    }
  }
}

function reduceHook(
  registry: AgentRegistry,
  event: AgentHookEvent,
): AgentRegistry {
  const existing = registry[event.ptyId];
  let agent: Agent;
  if (!existing || existing.state === "exited") {
    const allowed = existing
      ? REVIVES.has(event.kind)
      : CREATES.has(event.kind);
    if (!allowed) return registry;
    agent = create(
      event.ptyId,
      event.paneId,
      event.agent,
      "hook",
      "idle",
      event.at,
    );
  } else {
    // Expiry waits for the bridge, which first looks for a sub-agent's own
    // transcript; ending one here could end one that is still working.
    agent = existing;
  }

  const base: Agent = {
    ...agent,
    paneId: event.paneId,
    agent: event.agent,
    provenance: "hook",
    sessionId: event.sessionId ?? agent.sessionId,
    transcriptPath: event.transcriptPath ?? agent.transcriptPath,
    cwd: event.cwd ?? agent.cwd,
    updatedAt: event.at,
  };
  return put(registry, applyHook(base, event));
}

function applyHook(agent: Agent, event: AgentHookEvent): Agent {
  const at = event.at;
  switch (event.kind) {
    case "session-start": {
      if (event.reason === "compact") return agent;
      const fresh = quiet(agent, "none");
      return setState(
        { ...fresh, turn: 0, lastPrompt: null },
        "idle",
        null,
        at,
      );
    }
    case "prompt":
      return setState(
        {
          ...quiet(agent, "running"),
          turn: agent.turn + 1,
          lastPrompt: event.message ?? agent.lastPrompt,
        },
        "working",
        null,
        at,
      );
    case "tool-start": {
      const tool = event.tool;
      if (!tool || !ACTIVE.has(agent.state)) return agent;
      const entry: CurrentTool = {
        id: tool.id ?? null,
        name: tool.name,
        inputPreview: tool.inputPreview,
        startedAt: at,
      };
      const next: Agent = {
        ...agent,
        runningTools: newest(
          { ...agent.runningTools, [toolKey(tool)]: entry },
          MAX_RUNNING_TOOLS,
        ),
        currentTool: entry,
      };
      // Background hooks race the synchronous permission hook and parallel
      // tools run while another waits, so a start never means an approval was
      // answered.
      return agent.state === "needs-approval"
        ? next
        : setState(next, "working", null, at);
    }
    case "tool-end": {
      const tool = event.tool;
      const key = tool ? runningKey(agent.runningTools, tool) : null;
      let runningTools = agent.runningTools;
      if (key !== null) {
        const { [key]: _ended, ...rest } = runningTools;
        runningTools = rest;
      }
      const next: Agent = {
        ...agent,
        runningTools,
        currentTool: latest(runningTools),
      };
      const answered = tool
        ? agent.pendingPermissions.findIndex(
            (pending) =>
              pending.tool === tool.name &&
              pending.inputPreview === tool.inputPreview,
          )
        : -1;
      if (answered === -1) return next;
      const remaining = agent.pendingPermissions.filter(
        (_, index) => index !== answered,
      );
      const settled: Agent = { ...next, pendingPermissions: remaining };
      return remaining.length === 0
        ? setState(settled, "working", null, at)
        : settled;
    }
    case "permission-request": {
      const permission = event.permission;
      const next: Agent = {
        ...agent,
        lastMessage: event.message ?? agent.lastMessage,
        pendingPermissions: permission
          ? addPermission(agent.pendingPermissions, {
              requestId: permission.requestId ?? null,
              tool: permission.tool,
              inputPreview: permission.inputPreview,
              suggestions: permission.suggestions ?? [],
              at,
            })
          : agent.pendingPermissions,
      };
      return setState(next, "needs-approval", "permission", at);
    }
    case "permission-resolved": {
      const id = event.permission?.requestId;
      const index =
        id === undefined
          ? -1
          : agent.pendingPermissions.findIndex(
              (pending) => pending.requestId === id,
            );
      if (index === -1) return agent;
      const remaining = agent.pendingPermissions.filter(
        (_, position) => position !== index,
      );
      const cleared: Agent = { ...agent, pendingPermissions: remaining };
      // The agent dropping the hook means the user answered at its own prompt.
      const outcome = event.permission?.outcome;
      const answered =
        outcome === "allow" || outcome === "deny" || outcome === "agent-gone";
      // Other requests of the same terminal keep the approval state alive.
      return answered && remaining.length === 0
        ? setState(cleared, "working", null, at)
        : cleared;
    }
    case "notification": {
      const withMessage = {
        ...agent,
        lastMessage: event.message ?? agent.lastMessage,
      };
      const effect = notificationEffect(event.notificationType);
      if (!effect) return withMessage;
      if (effect.state === "needs-approval") {
        return agent.state === "needs-approval"
          ? withMessage
          : setState(withMessage, "needs-approval", effect.reason, at);
      }
      const settled =
        agent.state === "done" ||
        agent.state === "error" ||
        agent.state === "needs-approval";
      return settled
        ? withMessage
        : setState(withMessage, "needs-input", effect.reason, at);
    }
    case "stop": {
      const next = {
        ...quiet(agent),
        lastMessage: event.message ?? agent.lastMessage,
      };
      return event.reason === "aborted"
        ? setState(next, "idle", null, at)
        : setState(next, "done", null, at);
    }
    case "stop-failure":
      return setState(
        {
          ...quiet(agent),
          lastMessage: event.message ?? agent.lastMessage,
        },
        "error",
        "error",
        at,
      );
    case "interrupt":
      return setState(quiet(agent), "idle", null, at);
    case "subagent-start": {
      const subagent = event.subagent;
      if (!subagent) return agent;
      return {
        ...agent,
        subagents: newest(
          {
            ...agent.subagents,
            [subagent.id]: {
              id: subagent.id,
              type: subagent.type,
              state: "running",
              startedAt: at,
              endedAt: null,
              message: null,
            },
          },
          MAX_SUBAGENTS,
        ),
      };
    }
    case "subagent-stop": {
      const subagent = event.subagent;
      if (!subagent) return agent;
      const previous = agent.subagents[subagent.id];
      const next: Agent = {
        ...agent,
        subagents: newest(
          {
            ...agent.subagents,
            [subagent.id]: {
              id: subagent.id,
              type: subagent.type,
              state: "done",
              startedAt: previous?.startedAt ?? at,
              endedAt: at,
              message: event.message ?? previous?.message ?? null,
            },
          },
          MAX_SUBAGENTS,
        ),
      };
      // The last background sub-agent finishing after the agent's own turn
      // ended is the news: the agent is done (unseen) again, also over the
      // idle reminder, which is no question of its own.
      const busy = Object.values(next.subagents).some(
        (sub) => sub.state === "running",
      );
      const ended = turnOver(agent) && agent.state !== "error";
      // An expired one's own stop proves it ran on, so it counts as well.
      const finished = previous?.state === "running" || previous?.expired;
      return !busy && finished && ended
        ? setState(next, "done", null, at)
        : next;
    }
    case "session-end":
      return setState(quiet(agent, "none"), "idle", null, at);
  }
}
