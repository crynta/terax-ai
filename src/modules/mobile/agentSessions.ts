import {
  agentShownState,
  agentsByLeaf,
  useAgentRegistry,
} from "@/modules/agent-list";
import { useAgentMarks } from "@/modules/agent-list/marksStore";
import type { AgentRegistry } from "@/modules/agents/model";
import { leafIdForPty } from "@/modules/terminal";
import { type PhoneSession, phoneSessions } from "./lib/agentSessions";

type Marks = Readonly<Record<number, number>>;

const EMPTY: {
  registry: AgentRegistry | null;
  unread: Marks | null;
  sessions: Record<number, PhoneSession>;
} = { registry: null, unread: null, sessions: {} };

let cached = EMPTY;

/**
 * The phone's sessions: the same states the desktop's agent list shows, a turn marked unread
 * included. The same object until the agent model or the marks change; each change builds on the
 * last, which the timeline keeps current while phone access runs.
 */
export function currentPhoneSessions(): Record<number, PhoneSession> {
  const registry = useAgentRegistry.getState().registry;
  const unread = useAgentMarks.getState().unread;
  if (cached.registry !== registry || cached.unread !== unread) {
    cached = {
      registry,
      unread,
      sessions: phoneSessions(
        agentsByLeaf(registry, leafIdForPty),
        (agent) => agentShownState(agent),
        cached.sessions,
        (leaf) => leaf in unread,
      ),
    };
  }
  return cached.sessions;
}

/**
 * Forgets the last snapshot. While phone access is off nothing keeps it current, so a finish time
 * carried over from it would be stale.
 */
export function resetPhoneSessions(): void {
  cached = EMPTY;
}
