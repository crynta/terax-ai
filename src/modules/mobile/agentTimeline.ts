import { useAgentRegistry } from "@/modules/agent-list";
import { currentPhoneSessions, resetPhoneSessions } from "./agentSessions";
import {
  advanceTimeline,
  EMPTY_TIMELINE,
  type PaneLabel,
  startTimeline,
  type Timeline,
} from "./lib/dash";

let timeline: Timeline = EMPTY_TIMELINE;

/** When each agent's turn began and which agents ended, while phone access runs. */
export function currentTimeline(): Timeline {
  return timeline;
}

/**
 * Follows the agent model for the phone's dashboard. Labels are taken on every change, so an
 * agent whose pane closes is still named by the tab it ran in. Disconnecting forgets everything.
 */
export function connectAgentTimeline(
  labelOf: (leaf: number) => PaneLabel | null,
): () => void {
  const labels = new Map<number, PaneLabel>();
  const remember = (sessions: Record<number, unknown>) => {
    for (const key of Object.keys(sessions)) {
      const leaf = Number(key);
      const label = labelOf(leaf);
      if (label) labels.set(leaf, label);
    }
  };
  resetPhoneSessions();
  let sessions = currentPhoneSessions();
  remember(sessions);
  timeline = startTimeline(sessions, Date.now());
  const stop = useAgentRegistry.subscribe((state, prev) => {
    if (state.registry === prev.registry) return;
    const before = sessions;
    sessions = currentPhoneSessions();
    timeline = advanceTimeline(
      timeline,
      before,
      sessions,
      Date.now(),
      // A question stays inside its turn; anything else that resumes starts a new one.
      (leaf) => before[leaf]?.phase === "needs-you",
      (leaf) => {
        const live = labelOf(leaf);
        const saved = labels.get(leaf);
        return live ?? (saved ? { ...saved, open: false } : null);
      },
    );
    for (const key of Object.keys(before)) {
      if (!(key in sessions)) labels.delete(Number(key));
    }
    remember(sessions);
  });
  return () => {
    stop();
    labels.clear();
    timeline = EMPTY_TIMELINE;
    resetPhoneSessions();
  };
}
