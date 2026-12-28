import type { Sources } from "@/features/agents/lib/agentList";
import { sessionsToOpen } from "@/features/agents/lib/sessions";
import { expect, it } from "vitest";

const session = (id: number, state: string, stateSince: number) => ({
  ptyId: id,
  tabId: id,
  leafId: id,
  title: `Session ${id}`,
  session: {
    agent: "claude",
    sessionId: `s${id}`,
    state,
    stateSince,
    startedAt: 1,
    pendingPermissions: [],
    subagents: {
      helper: { name: "Look", type: "Explore", state: "running", startedAt: 1 },
    },
  },
});

it("puts who waits first, then the latest, and leaves out helpers", () => {
  const from = {
    agents: {},
    terminals: {
      1: session(1, "idle", 50),
      2: session(2, "working", 10),
      3: session(3, "needs-permission", 5),
      4: session(4, "idle", 90),
    },
  } as unknown as Sources;
  expect(sessionsToOpen(from).map(({ key }) => key)).toEqual([
    "3",
    "2",
    "4",
    "1",
  ]);
});
