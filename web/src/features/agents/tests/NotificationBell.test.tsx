import type {
  AgentEntity,
  AgentState,
  AgentsSummary,
  PendingPermission,
} from "@/core/commands";
import { NotificationBell } from "@/features/header/NotificationBell";
import { cleanup, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  agentAcknowledge: vi.fn().mockResolvedValue(null),
  agentHooksStatus: vi.fn().mockResolvedValue(false),
  agentDecisionRespond: vi.fn(),
}));

vi.mock("@/core/commands", () => ({ commands: native }));

beforeEach(() => native.agentDecisionRespond.mockReset());
afterEach(cleanup);

const summary: AgentsSummary = {
  activeCount: 3,
  badge: 2,
  waitingCount: 2,
  unreadCount: 0,
  attentionQueue: [1],
  local: "waiting",
  history: [],
};

const permission: PendingPermission = {
  requestId: "request-1",
  tool: "Read",
  inputPreview: "notes.txt",
  suggestions: [{ label: "Allow this directory" }],
  at: 4,
};

function agent(
  state: AgentState,
  permissions: PendingPermission[] = [],
): AgentEntity {
  return {
    tabId: 2,
    leafId: 3,
    activity: "attention",
    session: {
      ptyId: 1,
      agent: "codex",
      state,
      provenance: "hook",
      startedAt: 1,
      updatedAt: 4,
      stateSince: 4,
      runningTools: {},
      subagents: {},
      pendingPermissions: permissions,
      turn: 1,
    },
  };
}

async function openBell(
  state: AgentState = "needs-approval",
  requests = [permission],
) {
  const [entities, setEntities] = createSignal([agent(state, requests)]);
  const onActivate = vi.fn();
  const onActivateLocal = vi.fn();
  render(() => (
    <NotificationBell
      summary={summary}
      entities={entities()}
      onActivate={onActivate}
      onActivateLocal={onActivateLocal}
    />
  ));
  screen.getByRole("button", { name: "Agent notifications" }).click();
  flush();
  await screen.findByRole("dialog");
  return { setEntities, onActivate, onActivateLocal };
}

it("renders session updates and activates the owning terminal", async () => {
  const { setEntities, onActivate } = await openBell();
  expect(screen.getByRole("button", { name: "Codex waiting" })).toBeDefined();
  setEntities([agent("done")]);
  flush();
  expect(screen.queryByText("Read needs approval")).toBeNull();
  screen.getByRole("button", { name: "Codex finished" }).click();
  flush();
  expect(onActivate).toHaveBeenCalledWith(2, 3);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("opens the local assistant from its status row", async () => {
  const { onActivateLocal } = await openBell("working", []);
  screen.getByRole("button", { name: "Terax waiting" }).click();
  flush();
  expect(onActivateLocal).toHaveBeenCalledOnce();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it.each([
  ["Allow once", { behavior: "allow" }],
  ["Deny", { behavior: "deny" }],
  ["Ask in terminal", { behavior: "ask" }],
  ["Allow this directory", { behavior: "allow", remember: 0 }],
])(
  "submits %s once and waits for Rust to remove the request",
  async (label, decision) => {
    native.agentDecisionRespond.mockResolvedValue(true);
    const { setEntities } = await openBell();
    expect(screen.getByText("notes.txt")).toBeDefined();
    const action = screen.getByRole<HTMLButtonElement>("button", {
      name: label,
    });
    action.focus();
    action.click();
    action.click();
    flush();
    expect(native.agentDecisionRespond).toHaveBeenCalledOnce();
    expect(native.agentDecisionRespond).toHaveBeenCalledWith(
      "request-1",
      decision,
    );
    expect(action.disabled).toBe(true);
    expect(document.activeElement).toBe(screen.getByRole("dialog"));

    setEntities([agent("needs-approval", [{ ...permission }])]);
    flush();
    expect(screen.getByRole("button", { name: label })).toBe(action);
    expect(action.disabled).toBe(true);
    await Promise.resolve();
    setEntities([agent("working")]);
    flush();
    expect(screen.queryByRole("button", { name: label })).toBeNull();
  },
);

it("directs a request without a broker ID to the terminal", async () => {
  await openBell("needs-approval", [{ ...permission, requestId: null }]);
  expect(screen.getByText("Respond in the terminal.")).toBeDefined();
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  expect(native.agentDecisionRespond).not.toHaveBeenCalled();
});

it("handles a command failure and a request that already ended", async () => {
  native.agentDecisionRespond.mockRejectedValueOnce(new Error("IPC"));
  native.agentDecisionRespond.mockResolvedValueOnce(false);
  await openBell();
  const deny = screen.getByRole<HTMLButtonElement>("button", { name: "Deny" });
  deny.click();
  expect((await screen.findByRole("alert")).textContent).toContain(
    "Could not answer",
  );
  expect(deny.disabled).toBe(false);
  deny.click();
  expect(
    await screen.findByText("This request has already ended."),
  ).toBeDefined();
  expect(deny.disabled).toBe(true);
});
