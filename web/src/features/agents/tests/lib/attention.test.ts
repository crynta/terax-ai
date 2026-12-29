import { expect, it } from "vitest";
import { digest } from "@/features/agents/lib/attention";

const terminal = (id: number) => ({
  ptyId: id,
  leafId: id,
  tabId: id,
  title: `Task ${id}`,
  session: {
    ptyId: id,
    agent: "claude",
    state: "done",
    sessionId: `s${id}`,
    cwd: "/code/harbor",
    subagents: {},
    pendingPermissions: [],
    startedAt: 1,
    stateSince: 1,
  },
});
const line = (id: number, group = "new", kind = "finished") => ({
  id: `claude:s${id}`,
  subject: `claude:s${id}`,
  projectRoot: "/code/harbor",
  group,
  kind,
  version: 1,
  at: 1,
  text: "Done.",
  clauses: [],
  target: { kind: "pane", tabId: id, leafId: id, ptyId: id },
  sinceSeen: 1,
});

it("lists no new answer for the terminal on screen, but still what it waits for", () => {
  const from = {
    agents: {},
    terminals: { 1: terminal(1), 2: terminal(2) },
    tabs: [
      { id: 1, kind: "terminal", activeLeafId: 1 },
      { id: 2, kind: "terminal", activeLeafId: 2 },
    ],
    activeTabId: 1,
  };
  const read = (lines: unknown[]) =>
    digest({ lines } as never, from as never, {});
  expect(read([line(1), line(2)]).fresh.map((e) => e.key)).toEqual(["2"]);
  expect(read([line(1, "needs", "failed")]).needs).toHaveLength(1);
});
