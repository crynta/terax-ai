import type { MobileTerminal } from "./protocol";

/** The agent-store fields the dashboard reads; the store's own type stays private to it. */
export type TrackedSession = {
  agent: string;
  status: "working" | "waiting";
  startedAt: number;
  lastActivityAt: number;
  attentionSince: number | null;
};

/** An agent that exited or whose pane closed, kept for the phone's Ended lane. */
export type EndedAgent = {
  id: string;
  leaf: number;
  agent: string;
  title: string;
  space: string;
  startedAt: number;
  endedAt: number;
  /** The pane closed with it, so there is no terminal to open. */
  closed: boolean;
};

export type Timeline = {
  /** When the current turn of each pane's agent began. */
  turns: ReadonlyMap<number, number>;
  /** How long each current turn has waited for an answer, so far (ms). */
  waited: ReadonlyMap<number, number>;
  ended: readonly EndedAgent[];
  seq: number;
};

export type PaneLabel = {
  title: string;
  space: string;
  open: boolean;
  private: boolean;
};

export const MAX_ENDED = 12;
export const ENDED_KEEP_MS = 12 * 60 * 60 * 1000;

export const EMPTY_TIMELINE: Timeline = {
  turns: new Map(),
  waited: new Map(),
  ended: [],
  seq: 0,
};

/**
 * The timeline when phone access starts. The model does not keep when an agent's turn began, so a
 * running agent's turn is counted from when it entered its current state (for a question, when it
 * began to ask), never from when the agent was launched; without a usable time, from now.
 */
export function startTimeline(
  sessions: Readonly<Record<number, TrackedSession>>,
  now: number,
): Timeline {
  const turns = new Map<number, number>();
  for (const [key, session] of Object.entries(sessions)) {
    const entered =
      session.status === "waiting" && session.attentionSince !== null
        ? Math.min(session.lastActivityAt, session.attentionSince)
        : session.lastActivityAt;
    turns.set(
      Number(key),
      Number.isFinite(entered)
        ? Math.min(Math.max(entered, session.startedAt), now)
        : now,
    );
  }
  return { ...EMPTY_TIMELINE, turns };
}

/**
 * The timeline after one agent-store change. A turn starts when an agent appears or goes back to
 * work after finishing (not after a question, which stays inside the turn, and whose wait is added
 * to the turn's waited time). An agent that leaves the store is remembered as ended, except in a
 * private tab.
 */
export function advanceTimeline(
  timeline: Timeline,
  prev: Readonly<Record<number, TrackedSession>>,
  next: Readonly<Record<number, TrackedSession>>,
  now: number,
  askedLast: (leaf: number) => boolean,
  label: (leaf: number) => PaneLabel | null,
): Timeline {
  let turns: Map<number, number> | null = null;
  let waited: Map<number, number> | null = null;
  const edit = () => {
    turns ??= new Map(timeline.turns);
    return turns;
  };
  const editWaited = () => {
    waited ??= new Map(timeline.waited);
    return waited;
  };
  for (const [key, session] of Object.entries(next)) {
    const leaf = Number(key);
    const before = prev[leaf];
    if (!timeline.turns.has(leaf)) {
      edit().set(leaf, session.startedAt);
    } else if (
      before &&
      before.status === "waiting" &&
      session.status === "working"
    ) {
      if (askedLast(leaf)) {
        const from = before.attentionSince ?? before.lastActivityAt;
        const sofar = timeline.waited.get(leaf) ?? 0;
        editWaited().set(leaf, sofar + Math.max(0, now - from));
      } else {
        edit().set(leaf, now);
        if (timeline.waited.has(leaf)) editWaited().delete(leaf);
      }
    }
  }
  let ended: EndedAgent[] | null = null;
  let seq = timeline.seq;
  for (const [key, session] of Object.entries(prev)) {
    const leaf = Number(key);
    if (next[leaf]) continue;
    if (timeline.turns.has(leaf)) edit().delete(leaf);
    if (timeline.waited.has(leaf)) editWaited().delete(leaf);
    const where = label(leaf);
    if (!where || where.private) continue;
    seq += 1;
    ended ??= [...timeline.ended];
    ended.unshift({
      id: `e${seq}`,
      leaf,
      agent: session.agent,
      title: where.title,
      space: where.space,
      startedAt: session.startedAt,
      endedAt: now,
      closed: !where.open,
    });
  }
  if (!turns && !waited && !ended) return timeline;
  return {
    turns: turns ?? timeline.turns,
    waited: waited ?? timeline.waited,
    ended: ended ? ended.slice(0, MAX_ENDED) : timeline.ended,
    seq,
  };
}

/** What the transcript says about an agent's current turn (Claude Code and Codex only). */
export type AgentBrief = {
  files: number;
  activity: string | null;
  last: string | null;
  /** Subagents (Claude Code's Task tool) started in this turn and still running. */
  subagents: number;
  subagentNames: string[];
  /** Subagents launched in the background and not finished, from any turn (they outlive it). */
  backgroundAgents: number;
  /** Their newest descriptions (at most 12), newest first. */
  backgroundAgentNames: string[];
  /** Background shells (Bash with run_in_background) still running, from any turn. */
  shells: number;
  /** The newest of them (at most 12). */
  shellList: BackgroundShell[];
};

export type BackgroundShell = { description: string | null; command: string };

/** The background shells in an `agent_brief` reply; malformed entries are dropped. */
export function parseShellList(value: unknown): BackgroundShell[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((item) => {
    if (!item || typeof item !== "object") return [];
    const { description, command } = item as Record<string, unknown>;
    if (typeof command !== "string") return [];
    return [
      {
        description: typeof description === "string" ? description : null,
        command,
      },
    ];
  });
}

export type DashAgent = {
  leaf: number;
  /** When the agent entered its current state (Mac clock, ms). */
  since: number;
  /** When its current or last turn began. */
  turnStart: number;
  /** How long that turn has waited for an answer before the current state (ms). */
  waited: number;
  files: number | null;
  activity: string | null;
  last: string | null;
  subagents: number;
  subagentNames: string[];
  shells: number;
  shellList: BackgroundShell[];
  /** The bottom of the screen of an agent that asks, for the phone to read its menu. */
  prompt: string | null;
};

export type DashEnded = Omit<EndedAgent, "agent"> & {
  agent: string;
  agentKey: string;
};

export type DashPart = {
  agents: DashAgent[];
  ended: DashEnded[];
};

const TEXT_MAX = 280;

function clip(text: string | null | undefined): string | null {
  if (typeof text !== "string") return null;
  const trimmed = text.trim();
  if (!trimmed) return null;
  return trimmed.length > TEXT_MAX
    ? `${trimmed.slice(0, TEXT_MAX - 1)}…`
    : trimmed;
}

/**
 * The dashboard part of a watch reply: one entry per listed terminal that runs an agent, and the
 * agents that ended recently and are not running again in the same pane. Only listed terminals
 * appear, so private tabs never do.
 */
export function buildDash(
  terminals: readonly MobileTerminal[],
  sessions: Readonly<Record<number, TrackedSession>>,
  timeline: Timeline,
  briefs: ReadonlyMap<number, AgentBrief>,
  prompts: ReadonlyMap<number, string>,
  now: number,
  agentKey: (agent: string) => string,
  labelAgent: (agent: string) => string,
): DashPart {
  const agents: DashAgent[] = [];
  for (const terminal of terminals) {
    const session = sessions[terminal.leaf];
    if (!terminal.agentStatus || !session) continue;
    const since =
      terminal.agentStatus === "waiting"
        ? (session.attentionSince ?? session.lastActivityAt)
        : session.lastActivityAt;
    const brief = briefs.get(terminal.leaf);
    const settled =
      terminal.agentStatus === "done" || terminal.agentStatus === "idle";
    agents.push({
      leaf: terminal.leaf,
      since,
      turnStart: Math.min(
        timeline.turns.get(terminal.leaf) ?? session.startedAt,
        since,
      ),
      waited: timeline.waited.get(terminal.leaf) ?? 0,
      files: brief ? brief.files : null,
      activity: clip(brief?.activity),
      last: clip(brief?.last),
      // A turn's own sub-agents end with it; background ones outlive it, like shells.
      subagents:
        (settled ? 0 : (brief?.subagents ?? 0)) +
        (brief?.backgroundAgents ?? 0),
      subagentNames: [
        ...(settled ? [] : (brief?.subagentNames ?? [])),
        ...(brief?.backgroundAgentNames ?? []),
      ].slice(0, 12),
      // A background shell outlives the turn that started it.
      shells: brief?.shells ?? 0,
      shellList: brief?.shellList ?? [],
      prompt:
        terminal.agentStatus === "waiting"
          ? (prompts.get(terminal.leaf) ?? null)
          : null,
    });
  }
  const running = new Set(agents.map((agent) => agent.leaf));
  const ended = timeline.ended
    .filter(
      (entry) =>
        now - entry.endedAt <= ENDED_KEEP_MS && !running.has(entry.leaf),
    )
    .map((entry) => ({
      ...entry,
      agent: labelAgent(entry.agent),
      agentKey: agentKey(entry.agent) || "agent",
      closed:
        entry.closed || !terminals.some((item) => item.leaf === entry.leaf),
    }));
  return { agents, ended };
}
