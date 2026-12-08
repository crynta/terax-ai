import { agentShownState, type ListAgent } from "@/modules/agent-list/lib/agentList";

export type TabAgentBadge = "needs-you" | "working" | "done";

export type TabAgentStatus = {
  /** The agent whose icon the tab shows; never changes with its state. */
  agent: string | null;
  badge: TabAgentBadge | null;
};

export type TabPaneAgent = Pick<
  ListAgent,
  "agent" | "state" | "waitingReason" | "subagents"
> & { unread: boolean };

export const NO_AGENT_STATUS: TabAgentStatus = Object.freeze({
  agent: null,
  badge: null,
});

const RANK: Record<TabAgentBadge, number> = {
  done: 1,
  working: 2,
  "needs-you": 3,
};

function paneBadge(pane: TabPaneAgent): TabAgentBadge | null {
  const shown = agentShownState(pane);
  if (shown === "idle") return pane.unread ? "done" : null;
  return shown;
}

/**
 * One tab's agent icon and status badge, from its panes in pane order. The icon
 * is the first pane's agent, so a split tab's icon does not jump between agents
 * as their states change; the badge is the most urgent state of any pane.
 */
export function tabAgentStatus(
  panes: readonly (TabPaneAgent | undefined)[],
): TabAgentStatus {
  let agent: string | null = null;
  let badge: TabAgentBadge | null = null;
  for (const pane of panes) {
    if (!pane) continue;
    agent ??= pane.agent;
    const next = paneBadge(pane);
    if (next && (!badge || RANK[next] > RANK[badge])) badge = next;
  }
  return agent ? { agent, badge } : NO_AGENT_STATUS;
}
