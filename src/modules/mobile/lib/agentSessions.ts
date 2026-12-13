import type { TrackedSession } from "./dash";
import type { MobileAgent } from "./protocol";

/** What the desktop's agent list shows for an agent; null when it exited. */
export type AgentPhase = "needs-you" | "done" | "working" | "idle";

/** The agent-model fields the phone reads. */
export type PhaseAgent = {
  agent: string;
  startedAt: number;
  stateSince: number;
  attentionSince: number | null;
};

/** A dashboard session that also knows its phase, so the phone and the desktop agree. */
export type PhoneSession = TrackedSession & { phase: AgentPhase };

/** The phone's status for a phase: idle is a finished turn somebody has looked at. */
export function phoneStatus(phase: AgentPhase): MobileAgent["status"] {
  return phase === "needs-you" ? "waiting" : phase;
}

/**
 * The dashboard's sessions by pane, from the agent model; exited agents are left out. Looking at a
 * finished agent moves it from done to idle without moving when it finished, so that time is
 * carried over from `previous`. A seen turn the desktop marked unread is done again, as the
 * desktop's list shows it, and keeps the time the turn finished.
 */
export function phoneSessions<T extends PhaseAgent>(
  agents: Readonly<Record<number, T>>,
  phaseOf: (agent: T) => AgentPhase | null,
  previous: Readonly<Record<number, PhoneSession>> = {},
  markedUnread: (leaf: number) => boolean = () => false,
): Record<number, PhoneSession> {
  const sessions: Record<number, PhoneSession> = {};
  for (const [key, agent] of Object.entries(agents)) {
    const leaf = Number(key);
    const shown = phaseOf(agent);
    if (!shown) continue;
    const phase: AgentPhase =
      shown === "idle" && markedUnread(leaf) ? "done" : shown;
    const before = previous[leaf];
    const settled = shown === "idle";
    const finishedAt =
      settled &&
      before &&
      before.startedAt === agent.startedAt &&
      (before.phase === "done" || before.phase === "idle")
        ? before.lastActivityAt
        : null;
    sessions[leaf] = {
      agent: agent.agent,
      status: phase === "working" ? "working" : "waiting",
      startedAt: agent.startedAt,
      lastActivityAt: finishedAt ?? agent.stateSince,
      attentionSince:
        phase === "needs-you"
          ? (agent.attentionSince ?? agent.stateSince)
          : null,
      phase,
    };
  }
  return sessions;
}
