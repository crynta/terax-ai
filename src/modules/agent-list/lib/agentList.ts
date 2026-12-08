import type { AgentState, WaitingReason } from "@/modules/agents/model";

export type AgentRowState = "needs-you" | "done" | "working" | "idle";

/** The fields of a tracked agent the list reads, keyed by pane elsewhere. */
export type ListAgent = {
  agent: string;
  state: AgentState;
  waitingReason: WaitingReason | null;
  startedAt: number;
  stateSince: number;
  attentionSince: number | null;
  subagents?: Readonly<
    Record<
      string,
      { id: string; type: string; state: string; startedAt: number }
    >
  >;
};

/** A sub-agent working for a row's agent (Claude Code's Task or Agent calls). */
export type RowSubagent = { id: string; type: string; since: number };

/** Pins and unread marks by pane. */
export type AgentMarks = {
  pinned: Readonly<Record<number, number>>;
  unread: Readonly<Record<number, number>>;
};

const NO_MARKS: AgentMarks = { pinned: {}, unread: {} };

export type ListTab = {
  id: number;
  spaceId: string;
  title: string;
  leaves: readonly number[];
  activeLeafId: number;
};

export type ListSpace = { id: string; name: string };

export type AgentRow = {
  key: string;
  /** Null for the built-in Terax agent, which lives in the AI panel. */
  target: { tabId: number; leafId: number } | null;
  agent: string;
  state: AgentRowState;
  since: number;
  title: string;
  spaceId: string;
  spaceName: string;
  /** The pane the user is in right now. */
  current: boolean;
  /** Its tab is the one shown, so there is nothing to peek at. */
  shownTab: boolean;
  /** When the row was pinned to the top, or null. */
  pinnedAt: number | null;
  /** A seen turn the user marked unread: shown as Done. */
  unread: boolean;
  /** Sub-agents still running, oldest first. */
  subagents: RowSubagent[];
};

export type AgentGroup = {
  id: string;
  label: string;
  /** The most urgent state among the rows. */
  state: AgentRowState;
  rows: AgentRow[];
};

export type AgentSort = "priority" | "space";

export const LOCAL_SPACE_ID = "\0terax";

const RANK: Record<AgentRowState, number> = {
  "needs-you": 3,
  done: 2,
  working: 1,
  idle: 0,
};

export const STATE_LABEL: Record<AgentRowState, string> = {
  "needs-you": "Needs you",
  done: "Done",
  working: "Working",
  idle: "Idle",
};

const SECTIONS: readonly AgentRowState[] = [
  "needs-you",
  "done",
  "working",
  "idle",
];

/**
 * What the list shows for a model state. A fresh agent sits at its prompt, so
 * it is idle, and so is one that only reminds that it waits for a prompt. An
 * exited agent has no row.
 */
export function agentRowState(
  state: AgentState,
  reason: WaitingReason | null,
): AgentRowState | null {
  switch (state) {
    case "working":
      return "working";
    case "needs-approval":
    case "error":
      return "needs-you";
    case "needs-input":
      return reason === "idle" ? "idle" : "needs-you";
    case "done":
      return "done";
    case "starting":
    case "idle":
      return "idle";
    case "exited":
      return null;
  }
}

/**
 * The state an agent is shown in: its own, except that while one of its
 * sub-agents runs it is working, like Herdr's parents taking their busiest
 * sub-agent's place. Claude's background agents keep running after the turn
 * that started them ends; the agent is not done until they are.
 */
export function agentShownState(
  agent: Pick<ListAgent, "state" | "waitingReason" | "subagents">,
): AgentRowState | null {
  const own = agentRowState(agent.state, agent.waitingReason);
  if (own !== "done" && own !== "idle") return own;
  const busy = Object.values(agent.subagents ?? {}).some(
    (sub) => sub.state === "running",
  );
  return busy ? "working" : own;
}

/**
 * One row per agent, in space order, then tab order, then pane order. The
 * built-in Terax agent comes first. An agent whose tab is gone, or that exited, has no row.
 */
export function buildAgentRows(input: {
  /** Tracked agents by pane. */
  agents: Readonly<Record<number, ListAgent>>;
  tabs: readonly ListTab[];
  spaces: readonly ListSpace[];
  activeTabId: number;
  local: { agent: string; status: "working" | "waiting" } | null;
  marks?: AgentMarks;
}): AgentRow[] {
  const { agents, tabs, spaces, activeTabId, local } = input;
  const marks = input.marks ?? NO_MARKS;
  const rows: AgentRow[] = [];
  if (local) {
    rows.push({
      key: "local",
      target: null,
      agent: local.agent,
      state: local.status === "working" ? "working" : "needs-you",
      since: 0,
      title: "Terax agent",
      spaceId: LOCAL_SPACE_ID,
      spaceName: "Terax",
      current: false,
      shownTab: false,
      pinnedAt: null,
      unread: false,
      subagents: [],
    });
  }
  const order = new Map(spaces.map((space, index) => [space.id, index]));
  const names = new Map(spaces.map((space) => [space.id, space.name]));
  const sorted = tabs
    .map((tab, index) => ({ tab, index }))
    .sort(
      (a, b) =>
        (order.get(a.tab.spaceId) ?? spaces.length) -
          (order.get(b.tab.spaceId) ?? spaces.length) || a.index - b.index,
    );
  for (const { tab } of sorted) {
    tab.leaves.forEach((leafId, index) => {
      const agent = agents[leafId];
      const modelState = agent && agentShownState(agent);
      if (!agent || !modelState) return;
      const markedAt = marks.unread[leafId];
      const unread = modelState === "idle" && markedAt !== undefined;
      const state: AgentRowState = unread ? "done" : modelState;
      rows.push({
        key: `leaf-${leafId}`,
        target: { tabId: tab.id, leafId },
        agent: agent.agent,
        state,
        since: unread
          ? markedAt
          : state === "needs-you"
            ? (agent.attentionSince ?? agent.stateSince)
            : agent.stateSince,
        title: tab.leaves.length > 1 ? `${tab.title} ${index + 1}` : tab.title,
        spaceId: tab.spaceId,
        spaceName: names.get(tab.spaceId) ?? "Default",
        current: tab.id === activeTabId && tab.activeLeafId === leafId,
        shownTab: tab.id === activeTabId,
        pinnedAt: marks.pinned[leafId] ?? null,
        unread,
        subagents: runningSubagents(agent),
      });
    });
  }
  return rows;
}

/** Sub-agents still running, oldest first; background ones outlive their parent's turn. */
function runningSubagents(agent: ListAgent): RowSubagent[] {
  return Object.values(agent.subagents ?? {})
    .filter((sub) => sub.state === "running")
    .sort((a, b) => a.startedAt - b.startedAt)
    .map((sub) => ({ id: sub.id, type: sub.type, since: sub.startedAt }));
}

function mostUrgent(rows: readonly AgentRow[]): AgentRowState {
  let state: AgentRowState = "idle";
  for (const row of rows) {
    if (RANK[row.state] > RANK[state]) state = row.state;
  }
  return state;
}

/**
 * Pinned rows first, in the order they were pinned, then the rest grouped by
 * urgency (most recent change first inside a group) or by space (in the order
 * given). Empty groups are left out.
 */
export function groupAgentRows(
  rows: readonly AgentRow[],
  sort: AgentSort,
): AgentGroup[] {
  const pinned = rows
    .filter((row) => row.pinnedAt !== null)
    .sort((a, b) => (a.pinnedAt ?? 0) - (b.pinnedAt ?? 0));
  const head: AgentGroup[] = pinned.length
    ? [
        {
          id: PINNED_GROUP_ID,
          label: "Pinned",
          state: mostUrgent(pinned),
          rows: pinned,
        },
      ]
    : [];
  return [
    ...head,
    ...groupUnpinned(
      rows.filter((row) => row.pinnedAt === null),
      sort,
    ),
  ];
}

export const PINNED_GROUP_ID = "\0pinned";

function groupUnpinned(
  rows: readonly AgentRow[],
  sort: AgentSort,
): AgentGroup[] {
  if (sort === "priority") {
    return SECTIONS.flatMap((state) => {
      const members = rows
        .filter((row) => row.state === state)
        .sort((a, b) => b.since - a.since);
      return members.length
        ? [{ id: state, label: STATE_LABEL[state], state, rows: members }]
        : [];
    });
  }
  const groups: AgentGroup[] = [];
  for (const row of rows) {
    const last = groups[groups.length - 1];
    if (last && last.id === row.spaceId) last.rows.push(row);
    else {
      groups.push({
        id: row.spaceId,
        label: row.spaceName,
        state: "idle",
        rows: [row],
      });
    }
  }
  for (const group of groups) group.state = mostUrgent(group.rows);
  return groups;
}

/** Agents waiting for an answer, and agents that finished unseen or marked unread. */
export function countAttention(
  agents: Iterable<
    Pick<ListAgent, "state" | "waitingReason" | "subagents"> & {
      unread?: boolean;
    }
  >,
): { needsYou: number; done: number } {
  let needsYou = 0;
  let done = 0;
  for (const agent of agents) {
    const state = agentShownState(agent);
    if (state === "needs-you") needsYou += 1;
    else if (state === "done" || (state === "idle" && agent.unread)) done += 1;
  }
  return { needsYou, done };
}

/**
 * The pane `step` rows away from the current one, in the order the list shows
 * them (folded groups included), wrapping around. Without a current row, the
 * first or last. Null when no row has a pane.
 */
export function stepAgent(
  groups: readonly AgentGroup[],
  step: 1 | -1,
): { tabId: number; leafId: number } | null {
  const rows = groups
    .flatMap((group) => group.rows)
    .filter((row) => row.target);
  if (rows.length === 0) return null;
  const at = rows.findIndex((row) => row.current);
  const next =
    at < 0
      ? step === 1
        ? 0
        : rows.length - 1
      : (at + step + rows.length) % rows.length;
  return rows[next].target;
}

export function shortAge(ms: number): string {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}
