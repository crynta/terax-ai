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
 * carried over from `previous`.
 */
export function phoneSessions<T extends PhaseAgent>(
  agents: Readonly<Record<number, T>>,
  phaseOf: (agent: T) => AgentPhase | null,
  previous: Readonly<Record<number, PhoneSession>> = {},
): Record<number, PhoneSession> {
  const sessions: Record<number, PhoneSession> = {};
  for (const [leaf, agent] of Object.entries(agents)) {
    const phase = phaseOf(agent);
    if (!phase) continue;
    const before = previous[Number(leaf)];
    const finishedAt =
      phase === "idle" &&
      before &&
      before.startedAt === agent.startedAt &&
      (before.phase === "done" || before.phase === "idle")
        ? before.lastActivityAt
        : null;
    sessions[Number(leaf)] = {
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
