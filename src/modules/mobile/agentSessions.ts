import {
  agentShownState,
  agentsByLeaf,
  useAgentRegistry,
} from "@/modules/agent-list";
import type { AgentRegistry } from "@/modules/agents/model";
import { leafIdForPty } from "@/modules/terminal";
import { type PhoneSession, phoneSessions } from "./lib/agentSessions";

let cached: {
  registry: AgentRegistry;
  sessions: Record<number, PhoneSession>;
} = { registry: {}, sessions: {} };

/**
 * The phone's sessions: the same states the desktop's agent list shows. The same object until the
 * agent model changes; each change builds on the last, which the timeline keeps current while
 * phone access runs.
 */
export function currentPhoneSessions(): Record<number, PhoneSession> {
  const registry = useAgentRegistry.getState().registry;
  if (cached.registry !== registry) {
    cached = {
      registry,
      sessions: phoneSessions(
        agentsByLeaf(registry, leafIdForPty),
        (agent) => agentShownState(agent),
        cached.sessions,
      ),
    };
  }
  return cached.sessions;
}
