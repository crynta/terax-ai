import { leafIdForPty } from "@/modules/terminal";
import { useMemo } from "react";
import { countAttention } from "./lib/agentList";
import { useAgentMarks } from "./marksStore";
import { useAgentRegistry } from "./registryStore";

/** How many agents wait for an answer and how many finished unseen. */
export function useAgentAttention(): { needsYou: number; done: number } {
  const registry = useAgentRegistry((s) => s.registry);
  const unread = useAgentMarks((s) => s.unread);
  return useMemo(
    () =>
      countAttention(
        Object.values(registry).map((agent) => {
          const leafId = leafIdForPty(agent.ptyId);
          return {
            state: agent.state,
            waitingReason: agent.waitingReason,
            subagents: agent.subagents,
            unread: leafId !== null && leafId in unread,
          };
        }),
      ),
    [registry, unread],
  );
}
