import type {
  AgentModelEvent,
  ExpiringSubagents,
} from "@/modules/agents/model";

/** As many ids as `agent_subagent_activity` takes in one call. */
export const ACTIVITY_MAX_IDS = 16;

export type ActivityRequest = { ptyId: number; pane: number; ids: string[] };

/**
 * The native look-ups for sub-agents due to expire, at most
 * `ACTIVITY_MAX_IDS` per call. An agent without a pane has no transcript to
 * ask about, so its sub-agents simply expire.
 */
export function activityRequests(
  due: readonly ExpiringSubagents[],
): ActivityRequest[] {
  const requests: ActivityRequest[] = [];
  for (const { ptyId, paneId, ids } of due) {
    if (paneId === null) continue;
    for (let i = 0; i < ids.length; i += ACTIVITY_MAX_IDS) {
      requests.push({
        ptyId,
        pane: paneId,
        ids: ids.slice(i, i + ACTIVITY_MAX_IDS),
      });
    }
  }
  return requests;
}

/**
 * The model events for one native reply (`{ id: ms | null }`): a write time
 * for each id that was asked about and has one, never later than `now` (a
 * file clock ahead of ours must not keep a sub-agent alive for longer).
 */
export function activityEvents(
  request: ActivityRequest,
  reply: unknown,
  now: number,
): AgentModelEvent[] {
  if (typeof reply !== "object" || reply === null) return [];
  const times = new Map<string, unknown>(Object.entries(reply));
  const events: AgentModelEvent[] = [];
  for (const id of request.ids) {
    const at = times.get(id);
    if (typeof at !== "number" || !Number.isFinite(at)) continue;
    events.push({
      type: "subagent-activity",
      ptyId: request.ptyId,
      id,
      at: Math.min(at, now),
    });
  }
  return events;
}
