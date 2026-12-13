import { beforeEach, describe, expect, it, vi } from "vitest";

type FakeAgent = {
  agent: string;
  startedAt: number;
  stateSince: number;
  attentionSince: number | null;
  shown: "needs-you" | "done" | "working" | "idle" | null;
};

const stores = vi.hoisted(() => ({
  registry: {} as Record<number, unknown>,
  unread: {} as Record<number, number>,
}));

vi.mock("@/modules/agent-list", () => ({
  agentShownState: (agent: FakeAgent) => agent.shown,
  agentsByLeaf: (registry: Record<number, FakeAgent>) => registry,
  useAgentRegistry: { getState: () => ({ registry: stores.registry }) },
}));
vi.mock("@/modules/agent-list/marksStore", () => ({
  useAgentMarks: { getState: () => ({ unread: stores.unread }) },
}));
vi.mock("@/modules/terminal", () => ({ leafIdForPty: (pty: number) => pty }));

const { currentPhoneSessions, resetPhoneSessions } = await import(
  "./agentSessions"
);

function agent(shown: FakeAgent["shown"], stateSince: number): FakeAgent {
  return {
    agent: "claude",
    startedAt: 10,
    stateSince,
    attentionSince: null,
    shown,
  };
}

beforeEach(() => {
  stores.registry = {};
  stores.unread = {};
  resetPhoneSessions();
});

describe("currentPhoneSessions", () => {
  it("follows a desktop unread mark without an agent model change", () => {
    stores.registry = { 1: agent("idle", 500) };
    expect(currentPhoneSessions()[1].phase).toBe("idle");
    stores.unread = { 1: 900 };
    expect(currentPhoneSessions()[1].phase).toBe("done");
  });

  it("carries no finish time over a reset, as when phone access was off", () => {
    stores.registry = { 1: agent("done", 100) };
    currentPhoneSessions();
    resetPhoneSessions();
    stores.registry = { 1: agent("idle", 900) };
    expect(currentPhoneSessions()[1].lastActivityAt).toBe(900);
  });
});
