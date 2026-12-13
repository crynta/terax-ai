import { describe, expect, it } from "vitest";
import { type AgentPhase, phoneSessions, phoneStatus } from "./agentSessions";

describe("phoneStatus", () => {
  it.each([
    ["working", "working"],
    ["needs-you", "waiting"],
    ["done", "done"],
    ["idle", "idle"],
  ] as const)("shows %s as %s", (phase, status) => {
    expect(phoneStatus(phase)).toBe(status);
  });
});

describe("phoneSessions", () => {
  const agent = (phase: AgentPhase | null, stateSince: number) => ({
    agent: "claude",
    startedAt: 10,
    stateSince,
    attentionSince: phase === "needs-you" ? stateSince - 5 : null,
    phase,
  });

  it("keeps each pane's phase and leaves out exited agents", () => {
    const sessions = phoneSessions(
      {
        1: agent("working", 100),
        2: agent("needs-you", 200),
        3: agent("idle", 300),
        4: agent(null, 400),
      },
      (entry) => entry.phase,
    );
    expect(Object.keys(sessions)).toEqual(["1", "2", "3"]);
    expect(sessions[1]).toMatchObject({
      status: "working",
      lastActivityAt: 100,
      attentionSince: null,
    });
    expect(sessions[2]).toMatchObject({
      status: "waiting",
      attentionSince: 195,
      phase: "needs-you",
    });
    expect(sessions[3]).toMatchObject({ status: "waiting", phase: "idle" });
  });

  it("keeps when a turn finished once somebody has looked at it", () => {
    const phaseOf = (entry: ReturnType<typeof agent>) => entry.phase;
    const done = phoneSessions({ 1: agent("done", 100) }, phaseOf);
    const seen = phoneSessions({ 1: agent("idle", 900) }, phaseOf, done);
    expect(seen[1]).toMatchObject({ phase: "idle", lastActivityAt: 100 });
    const later = phoneSessions({ 1: agent("idle", 900) }, phaseOf, seen);
    expect(later[1].lastActivityAt).toBe(100);
    const interrupted = phoneSessions(
      { 1: agent("idle", 900) },
      phaseOf,
      phoneSessions({ 1: agent("working", 50) }, phaseOf),
    );
    expect(interrupted[1].lastActivityAt).toBe(900);
  });

  it("shows a seen turn marked unread on the desktop as done, keeping when it finished", () => {
    const phaseOf = (entry: ReturnType<typeof agent>) => entry.phase;
    const done = phoneSessions({ 1: agent("done", 100) }, phaseOf);
    const seen = phoneSessions({ 1: agent("idle", 900) }, phaseOf, done);
    const marked = phoneSessions(
      { 1: agent("idle", 900), 2: agent("working", 50) },
      phaseOf,
      seen,
      (leaf) => leaf === 1 || leaf === 2,
    );
    expect(marked[1]).toMatchObject({
      phase: "done",
      status: "waiting",
      lastActivityAt: 100,
    });
    expect(phoneStatus(marked[1].phase)).toBe("done");
    expect(marked[2].phase).toBe("working");
    const read = phoneSessions({ 1: agent("idle", 900) }, phaseOf, marked);
    expect(read[1]).toMatchObject({ phase: "idle", lastActivityAt: 100 });
  });
});
