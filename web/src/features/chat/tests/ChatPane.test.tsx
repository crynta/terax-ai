import type {
  QueuedEdit_Serialize,
  Settings_Serialize,
  Value,
} from "@/core/commands";
import type { StateValue } from "@/core/stream";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ChatPane, { type ChatPaneProps } from "../ChatPane";
import { chatClient, type ChatClient } from "../runtime";

const TEST_SESSION = "session";
const OTHER_SESSION = "other";
const user = {
  id: "user",
  role: "user",
  parts: [{ type: "text", text: "Explain this" }],
};
const tool = {
  type: "tool-write_file",
  toolCallId: "call",
  state: "approval-requested",
  input: { path: "example.txt", content: "Proposed" },
  approval: { id: "approval" },
};

let resize: () => void;
beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: () => void) {
        resize = callback;
      }
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", () => ({ matches: true }));
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function fixture(
  overrides: Partial<ChatClient> = {},
  onRunInTerminal?: ChatPaneProps["onRunInTerminal"],
  props: Partial<ChatPaneProps> = {},
) {
  const [topic, setTopic] = createSignal<StateValue>();
  let history: Value[] = [];
  const list = {
    activeId: TEST_SESSION,
    sessions: [
      { id: TEST_SESSION, title: "Current chat", createdAt: 1, updatedAt: 1 },
      { id: OTHER_SESSION, title: "Earlier chat", createdAt: 1, updatedAt: 1 },
    ],
  };
  const client = {
    aiSessionList: vi.fn(async () => list),
    aiSessionCreate: vi.fn().mockResolvedValue("new"),
    aiSessionLoadConversation: vi.fn(async (id: string) => ({
      version: 2,
      messages:
        id === OTHER_SESSION
          ? [
              {
                id: "migrated",
                role: "assistant",
                parts: [{ type: "text", text: "**From migrated history**" }],
              },
            ]
          : history,
    })),
    aiSessionSetActive: vi.fn().mockResolvedValue(null),
    aiSessionRename: vi.fn().mockResolvedValue(null),
    aiSessionDeleteConversation: vi.fn().mockResolvedValue(null),
    aiProfilesLoad: vi.fn().mockResolvedValue({
      builtin: [
        { id: "coder", name: "Coder" },
        { id: "reviewer", name: "Reviewer" },
      ],
      custom: [],
      activeId: "coder",
    }),
    aiProfilesSave: vi.fn().mockResolvedValue(null),
    aiStartTurn: vi.fn(() => new Promise<never>(() => {})),
    aiCancelTurn: vi.fn().mockResolvedValue(null),
    aiApprovalDecision: vi.fn().mockResolvedValue(null),
    aiPendingPlan: vi.fn().mockResolvedValue([]),
    aiPlanDecision: vi.fn(),
    settingsUpdate: vi.fn().mockResolvedValue(null),
    useTurn: vi.fn((id: string) => ({
      get value() {
        return id === TEST_SESSION ? topic() : undefined;
      },
    })),
    models: () => [
      { id: "first", name: "First Model" },
      { id: "second", name: "Second Model" },
    ],
    ...overrides,
  } satisfies ChatClient;

  const publish = (
    events: StateValue[],
    options: {
      status?: "running" | "finished" | "failed";
      first?: number;
      pending?: { id: string; toolCallId: string };
      attemptId?: string;
      checkpoint?: number;
    } = {},
  ) => {
    const first = options.first ?? 0;
    setTopic({
      cursor: {
        turnId: "user",
        attemptId: options.attemptId ?? "attempt",
        firstSequence: first,
        nextSequence: first + events.length,
        status: options.status ?? "running",
      },
      ...(options.pending ? { pendingApproval: options.pending } : {}),
      ...(options.checkpoint === undefined
        ? {}
        : { checkpointSequence: options.checkpoint }),
      ...Object.fromEntries(
        events.map((event, index) => [
          String(first + index).padStart(20, "0"),
          event,
        ]),
      ),
    });
    flush();
  };

  const view = render(() => (
    <ChatPane
      client={client}
      cwd="/workspace"
      workspaceRoot="/workspace"
      workspace={{ kind: "local" }}
      onRunInTerminal={onRunInTerminal}
      onClose={() => {}}
      onOpenSettings={() => {}}
      {...props}
    />
  ));

  return {
    ...view,
    client,
    publish,
    setHistory: (messages: Value[]) => {
      history = messages;
    },
  };
}

const step = { type: "step", value: 1 };
const delta = (text: string) => ({
  type: "wire",
  value: { type: "textDelta", data: text },
});

it("keeps a single leading disclosure open as the provider interleaves summary and text", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const summary = (text: string) => ({
    type: "wire",
    value: { type: "reasoningDelta", data: { text } },
  });
  const first = [step, delta("Result"), summary("First note")];
  view.publish(first);
  const title = await view.findByText("Reasoning");
  const details = title.closest("details");
  expect(details?.nextElementSibling?.textContent).toContain("Result");
  fireEvent.click(title);
  await view.findByText("First note");
  view.publish([...first, delta("Second line"), summary("Second note")]);
  await view.findByText("Second note");
  expect(view.getAllByText("Reasoning")).toEqual([title]);
  expect(details?.open).toBe(true);
  expect(details?.textContent).toContain("First note");
  expect(view.getByText("Second line").closest("details")).toBeNull();
});

it("groups only nonempty summaries within each saved reply and keeps tool order", async () => {
  const view = fixture();
  const read = (path: string) => ({
    type: "tool-read_file",
    state: "output-available",
    toolCallId: path,
    input: { path },
  });
  const reply: Value = {
    id: "first",
    role: "assistant",
    parts: [
      { type: "text", text: "First answer" },
      { type: "reasoning", text: "Earlier note" },
      read("a.ts"),
      { type: "reasoning", text: "\t \n" },
      read("b.ts"),
      { type: "reasoning", text: "" },
      { ...read("c.ts"), state: "approval-requested" },
      read("d.ts"),
      { type: "reasoning", text: "Later note" },
      { ...read("e.ts"), output: { ok: false, error: "File unavailable" } },
      { type: "text", text: "After files" },
    ],
  };
  const original = structuredClone(reply);
  view.setHistory([
    reply,
    {
      id: "empty",
      role: "assistant",
      parts: [
        { type: "reasoning", text: "" },
        { type: "reasoning", text: " \r\n\t" },
        { type: "text", text: "No notes" },
      ],
    },
    {
      id: "next",
      role: "assistant",
      parts: [{ type: "reasoning", text: "Other reply" }],
    },
  ]);
  const first = await view.findByText("First answer");
  const summaries = view.getAllByText("Reasoning");
  expect(summaries).toHaveLength(2);
  const files = view.getByText("2 files");
  expect(files.closest("details")?.textContent).not.toContain("c.ts");
  expect(
    view.getByText("Approval requested").closest("details")?.textContent,
  ).toContain("c.ts");
  expect(view.getByText("Failed").closest("details")?.textContent).toContain(
    "e.ts",
  );
  expect(view.getByText("File unavailable")).toBeTruthy();
  expect(
    first.compareDocumentPosition(files) & Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  expect(
    files.compareDocumentPosition(view.getByText("After files")) &
      Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  fireEvent.click(summaries[0]);
  await view.findByText("Earlier note");
  expect(view.getByText("Later note").closest("details")).toBe(
    summaries[0].closest("details"),
  );
  expect(view.queryByText("Other reply")).toBeNull();
  expect(reply).toEqual(original);
});

it("renders streaming deltas once and follows content until the reader scrolls up", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  view.setHistory([user]);
  view.publish([step, delta("Hello ")]);
  await view.findByText("Explain this");
  await view.findByText("Hello");
  const viewport = view.getByRole("log").firstElementChild as HTMLDivElement;
  let height = 500;
  Object.defineProperties(viewport, {
    clientHeight: { value: 100 },
    scrollHeight: { get: () => height },
  });
  view.publish([step, delta("Hello "), delta("**world**")]);
  expect(view.getByText("world").tagName).toBe("STRONG");
  expect(view.getByText("world").closest("p")?.textContent).toBe("Hello world");
  resize();
  await waitFor(() => expect(viewport.scrollTop).toBe(400));

  fireEvent.wheel(viewport, { deltaY: -100 });
  viewport.scrollTop = 100;
  fireEvent.scroll(viewport);
  height = 600;
  view.publish([step, delta("Hello "), delta("**world**"), delta("!")]);
  resize();
  expect(viewport.scrollTop).toBe(100);
  fireEvent.click(view.getByRole("button", { name: "Scroll to bottom" }));
  await waitFor(() => expect(viewport.scrollTop).toBe(500));
});

const approval = { type: "approval", value: { id: "approval", call: tool } };
const pendingApproval = { id: "approval", toolCallId: "call" };

it("responds to the active approval and renders the returned tool result", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  view.setHistory([user]);
  view.publish([step, approval], { pending: pendingApproval });
  fireEvent.click(await view.findByText("Inspect tool input"));
  await view.findByText(/"content": "Proposed"/);
  fireEvent.click(await view.findByRole("button", { name: "Approve" }));
  expect(view.client.aiApprovalDecision).toHaveBeenCalledWith(
    TEST_SESSION,
    "approval",
    true,
  );
  view.publish([
    step,
    approval,
    {
      type: "toolResult",
      value: {
        ...tool,
        state: "output-available",
        output: { ok: true, path: "example.txt", bytesWritten: 8 },
      },
    },
  ]);
  expect(view.queryByRole("button", { name: "Approve" })).toBeNull();
  const result = view.getByText("Completed").closest("summary");
  if (!result) throw new Error("Tool result disclosure is missing");
  fireEvent.click(result);
  expect(await view.findByText(/(8B)/)).toBeDefined();
});

it("keeps a follow-up draft until the pending tool decision settles", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  view.setHistory([user]);
  view.publish([step, approval], { pending: pendingApproval });
  const deny = await view.findByRole("button", { name: "Deny" });
  const input = view.getByRole("textbox", { name: "Message" });
  const text = "Keep the original file";
  fireEvent.input(input, { target: { value: text } });
  flush();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(view.client.aiStartTurn).not.toHaveBeenCalled();
  expect(view.client.aiApprovalDecision).not.toHaveBeenCalled();
  expect(view.getByDisplayValue(text)).toBe(input);

  fireEvent.click(deny);
  expect(view.client.aiApprovalDecision).toHaveBeenCalledExactlyOnceWith(
    TEST_SESSION,
    "approval",
    false,
  );
  fireEvent.keyDown(input, { key: "Enter" });
  expect(view.client.aiStartTurn).not.toHaveBeenCalled();

  const denied = { ...tool, state: "output-denied" };
  view.setHistory([user, { id: "reply", role: "assistant", parts: [denied] }]);
  view.publish([step, approval, { type: "toolResult", value: denied }], {
    status: "finished",
  });
  await view.findByRole("button", { name: "Send" });
  expect(view.queryByRole("button", { name: "Deny" })).toBeNull();
  expect(view.client.aiStartTurn).not.toHaveBeenCalled();
  fireEvent.keyDown(view.getByDisplayValue(text), { key: "Enter" });
  await waitFor(() =>
    expect(view.client.aiStartTurn).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ sessionId: TEST_SESSION, text }),
    ),
  );
});

it("lets the same approval be retried after a failure without sending the draft", async () => {
  const decide = vi
    .fn()
    .mockRejectedValueOnce(new Error("Could not send decision"))
    .mockResolvedValue(null);
  const view = fixture({ aiApprovalDecision: decide });
  await view.findByText("Ask Terax anything");
  view.publish([step, approval], { pending: pendingApproval });
  const input = view.getByRole("textbox", { name: "Message" });
  fireEvent.input(input, { target: { value: "Leave it alone" } });
  fireEvent.click(await view.findByRole("button", { name: "Deny" }));
  await view.findByText("Could not send decision");
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.click(view.getByRole("button", { name: "Deny" }));
  flush();
  expect(decide.mock.calls).toEqual([
    [TEST_SESSION, "approval", false],
    [TEST_SESSION, "approval", false],
  ]);
  expect(view.queryByText("Could not send decision")).toBeNull();
  expect(view.getByDisplayValue("Leave it alone")).toBe(input);
  expect(view.client.aiStartTurn).not.toHaveBeenCalled();
});

it("ignores an earlier failed decision while the next approval is being answered", async () => {
  let fail!: (error: Error) => void;
  const first = new Promise<null>((_, reject) => {
    fail = reject;
  });
  const decide = vi.fn().mockReturnValueOnce(first).mockResolvedValue(null);
  const view = fixture({ aiApprovalDecision: decide });
  await view.findByText("Ask Terax anything");
  view.publish([step, approval], { pending: pendingApproval });
  fireEvent.click(await view.findByRole("button", { name: "Deny" }));

  const next = { ...tool, toolCallId: "second", approval: { id: "next" } };
  view.publish(
    [
      step,
      approval,
      { type: "toolResult", value: { ...tool, state: "output-denied" } },
      { type: "approval", value: { id: "next", call: next } },
    ],
    { pending: { id: "next", toolCallId: "second" } },
  );
  const approve = view.getByRole("button", { name: "Approve" });
  fireEvent.click(approve);
  flush();
  expect(approve.hasAttribute("disabled")).toBe(true);
  fail(new Error("Decision already taken"));
  await expect(first).rejects.toThrow("Decision already taken");
  flush();
  const current = view.getByRole("button", { name: "Approve" });
  fireEvent.click(current);
  expect(decide.mock.calls).toEqual([
    [TEST_SESSION, "approval", false],
    [TEST_SESSION, "next", true],
  ]);
  expect(current.hasAttribute("disabled")).toBe(true);
  expect(view.queryByText("Decision already taken")).toBeNull();
});

it("recovers from an evicted prefix using the native checkpoint and approval identity", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const pending = { id: "approval", toolCallId: "call" };
  view.setHistory([
    user,
    {
      id: "native",
      role: "assistant",
      parts: [{ type: "text", text: "Saved checkpoint" }, tool],
    },
  ]);
  view.publish([delta("An unsafe duplicate")], {
    first: 8,
    pending,
    checkpoint: 9,
  });
  await view.findByText("Saved checkpoint");
  expect(view.queryByText("An unsafe duplicate")).toBeNull();
  fireEvent.click(await view.findByRole("button", { name: "Deny" }));
  expect(view.client.aiApprovalDecision).toHaveBeenCalledWith(
    TEST_SESSION,
    "approval",
    false,
  );
  view.setHistory([
    user,
    {
      id: "native",
      role: "assistant",
      parts: [{ type: "text", text: "Later checkpoint" }],
    },
  ]);
  view.publish([], { first: 9, checkpoint: 10 });
  await view.findByText("Later checkpoint");
  expect(view.queryByRole("button", { name: "Deny" })).toBeNull();
});

it("loads migrated history and changes settings from the model picker", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  flush();
  fireEvent.click(await screen.findByRole("button", { name: "Earlier chat" }));
  expect((await view.findByText("From migrated history")).tagName).toBe(
    "STRONG",
  );
  expect(view.client.aiSessionSetActive).toHaveBeenCalledWith(OTHER_SESSION);
  fireEvent.click(view.getByRole("button", { name: "Model" }));
  fireEvent.click(await screen.findByRole("button", { name: "Second Model" }));
  expect(view.client.settingsUpdate).toHaveBeenCalledWith(
    { defaultModelId: "second", recentModelIds: ["second"] },
    true,
  );
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Use this model" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  expect(view.client.aiStartTurn).toHaveBeenCalledWith(
    expect.objectContaining({
      sessionId: OTHER_SESSION,
      modelId: "second",
      text: "Use this model",
    }),
  );
  flush();
  fireEvent.click(view.getByRole("button", { name: "Stop" }));
  expect(view.client.aiCancelTurn).toHaveBeenCalledWith(OTHER_SESSION);
});

it("shows a saved legacy model but only offers current models for new turns", async () => {
  const view = fixture({ models: chatClient.models }, undefined, {
    settings: {
      defaultModelId: "grok-build-0.1",
      recentModelIds: ["grok-build-0.1"],
    } as Settings_Serialize,
  });
  await view.findByText("Ask Terax anything");
  const trigger = view.getByRole("button", { name: "Model" });
  expect(trigger.textContent).toContain("Grok Build 0.1");
  fireEvent.click(trigger);
  const search = await screen.findByRole("searchbox", {
    name: "Search models",
  });
  expect(screen.queryByRole("button", { name: "Grok Build 0.1" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Recent" }));
  flush();
  expect(screen.queryByRole("button", { name: "Grok Build 0.1" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "All" }));
  flush();
  fireEvent.input(search, { target: { value: "gpt-6.3-astra" } });
  flush();
  fireEvent.keyDown(search, { key: "Enter" });
  expect(view.client.settingsUpdate).toHaveBeenCalledWith(
    expect.objectContaining({ defaultModelId: "gpt-6.3-astra" }),
    true,
  );
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Review this change" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  expect(view.client.aiStartTurn).toHaveBeenCalledWith(
    expect.objectContaining({ modelId: "gpt-6.3-astra" }),
  );
});

it("filters models by provider, searches with keyboard selection, and persists favorites and recents", async () => {
  const view = fixture({
    models: () => [
      {
        id: "first",
        name: "First Model",
        provider: "OpenAI",
        keywords: "coding",
      },
      {
        id: "second",
        name: "Second Model",
        provider: "Anthropic",
        keywords: "coding",
      },
      {
        id: "third",
        name: "Third Model",
        provider: "Anthropic",
        keywords: "coding",
      },
    ],
  });
  await view.findByText("Ask Terax anything");
  const trigger = view.getByRole("button", { name: "Model" });
  fireEvent.click(trigger);
  const search = await screen.findByRole("searchbox", {
    name: "Search models",
  });
  expect(document.activeElement).toBe(search);

  fireEvent.click(
    screen.getByRole("button", { name: "Favorite Second Model" }),
  );
  expect(view.client.settingsUpdate).toHaveBeenCalledWith(
    { favoriteModelIds: ["second"] },
    true,
  );
  fireEvent.click(screen.getByRole("button", { name: "Favorites" }));
  flush();
  expect(screen.getByRole("button", { name: "Second Model" })).toBeDefined();
  expect(screen.queryByRole("button", { name: "Third Model" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "All" }));
  fireEvent.click(screen.getByRole("button", { name: "Anthropic" }));
  fireEvent.input(search, { target: { value: "coding" } });
  flush();
  expect(screen.queryByRole("button", { name: "First Model" })).toBeNull();
  fireEvent.keyDown(search, { key: "ArrowDown" });
  flush();
  fireEvent.keyDown(search, { key: "Enter" });
  expect(view.client.settingsUpdate).toHaveBeenCalledWith(
    { defaultModelId: "third", recentModelIds: ["third"] },
    true,
  );

  flush();
  fireEvent.click(trigger);
  fireEvent.click(await screen.findByRole("button", { name: "Recent" }));
  flush();
  expect(screen.getByRole("button", { name: "Third Model" })).toBeDefined();
  expect(screen.queryByRole("button", { name: "Second Model" })).toBeNull();
  fireEvent.keyDown(screen.getByRole("searchbox"), { key: "Escape" });
  flush();
  expect(screen.queryByRole("dialog", { name: "Choose model" })).toBeNull();
  expect(document.activeElement).toBe(trigger);
});

it("switches sessions while native work continues and restores its pending approval", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Start a turn" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  await view.findByRole("button", { name: "Stop" });
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(await screen.findByRole("button", { name: "Earlier chat" }));
  await view.findByText("From migrated history");
  expect(view.client.aiCancelTurn).not.toHaveBeenCalled();
  expect(view.queryByRole("button", { name: "Stop" })).toBeNull();
  view.setHistory([user, { id: "native", role: "assistant", parts: [tool] }]);
  view.publish([], {
    first: 7,
    pending: { id: "approval", toolCallId: "call" },
  });
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(await screen.findByRole("button", { name: "Current chat" }));
  fireEvent.click(await view.findByRole("button", { name: "Deny" }));
  expect(view.client.aiApprovalDecision).toHaveBeenCalledWith(
    TEST_SESSION,
    "approval",
    false,
  );
});

it("moves off a deleted session when a newer refresh supersedes the delete's list", async () => {
  const remaining = {
    activeId: TEST_SESSION,
    sessions: [
      { id: TEST_SESSION, title: "Current chat", createdAt: 1, updatedAt: 1 },
    ],
  };
  let settleTurn!: () => void;
  const turn = new Promise<never>((resolve) => {
    settleTurn = () => resolve(undefined as never);
  });
  const pendingLists: Array<(value: typeof remaining) => void> = [];
  let lists = 0;
  const view = fixture({
    aiStartTurn: vi.fn(() => turn),
    aiSessionList: vi.fn(() => {
      lists += 1;
      if (lists === 1) {
        return Promise.resolve({
          activeId: TEST_SESSION,
          sessions: [
            {
              id: TEST_SESSION,
              title: "Current chat",
              createdAt: 1,
              updatedAt: 1,
            },
            {
              id: OTHER_SESSION,
              title: "Earlier chat",
              createdAt: 1,
              updatedAt: 1,
            },
          ],
        });
      }
      if (lists <= 3) {
        return new Promise<typeof remaining>((resolve) => {
          pendingLists.push(resolve);
        });
      }
      return Promise.resolve(remaining);
    }),
  });
  await view.findByText("Ask Terax anything");
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Start a turn" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  await view.findByRole("button", { name: "Stop" });
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(await screen.findByRole("button", { name: "Earlier chat" }));
  await view.findByText("From migrated history");
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "Delete Earlier chat" }),
  );
  await waitFor(() => expect(pendingLists).toHaveLength(1));
  settleTurn();
  await waitFor(() => expect(pendingLists).toHaveLength(2));
  pendingLists[0](remaining);
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "Delete Earlier chat" }),
    ).toBeNull(),
  );
  pendingLists[1](remaining);
  flush();
  await waitFor(() =>
    expect(
      view.getByRole("button", { name: "Switch session" }).textContent,
    ).toContain("Current chat"),
  );
});

it("persists a new session before mounting its history", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  // A chat without a title has the same name and stands below.
  const [create] = await screen.findAllByRole("button", { name: "New chat" });
  fireEvent.click(create);
  await waitFor(() => {
    expect(view.client.aiSessionCreate).toHaveBeenCalledOnce();
    expect(view.client.aiSessionLoadConversation).toHaveBeenCalledWith("new");
  });
});

it("reviews original and proposed content and reports the preserved version on conflict", async () => {
  const edit: QueuedEdit_Serialize = {
    id: "edit",
    kind: "edit",
    path: "/workspace/example.txt",
    originalContent: "old value",
    proposedContent: "new value",
    isNewFile: false,
  };
  let pending = [edit];
  const decide = vi.fn(
    async (_session: string, _id: string, accept: boolean) => {
      if (accept)
        throw new Error(
          "file changed during AI write; displaced version saved at /workspace/recovery",
        );
      pending = [];
      return edit;
    },
  );
  const view = fixture({
    aiPendingPlan: vi.fn(async () => pending),
    aiPlanDecision: decide,
  });
  fireEvent.click(await view.findByRole("button", { name: "Review 1 change" }));
  flush();
  fireEvent.click(view.getByText("Show diff"));
  flush();
  expect(view.getByText(/old value/)).toBeDefined();
  expect(view.getByText(/new value/)).toBeDefined();
  fireEvent.click(view.getByRole("button", { name: "Accept" }));
  expect((await view.findByRole("alert")).textContent).toContain(
    "/workspace/recovery",
  );
  await waitFor(() => {
    expect(
      view.getByRole("button", { name: "Reject" }).hasAttribute("disabled"),
    ).toBe(false);
  });
  fireEvent.click(view.getByRole("button", { name: "Reject" }));
  await view.findByText("0 pending changes");
  expect(decide).toHaveBeenCalledWith(TEST_SESSION, edit.id, false, {
    kind: "local",
  });
});

const todoResult = {
  type: "toolResult",
  value: {
    type: "tool-todo_write",
    toolCallId: "todo-call",
    state: "output-available",
    output: { ok: true },
  },
};

it("restores native todos and refreshes after a successful todo tool result", async () => {
  let todos = [{ id: "write", title: "Write coverage", status: "pending" }];
  const loadTodos = vi.fn(async () => todos);
  const view = fixture({ aiTodosLoad: loadTodos });
  await view.findByText("Write coverage");
  expect(view.getByText("0/1")).toBeDefined();
  todos = [{ ...todos[0], status: "completed" }];
  view.publish([step, todoResult]);
  await view.findByText("1/1");
  view.publish([step, todoResult, delta("All done")]);
  expect(loadTodos).toHaveBeenCalledTimes(2);
});

it("keeps the result of a todo write when the initial read finishes last", async () => {
  let completeFirst!: (items: Value[]) => void;
  const first = new Promise<Value[]>((resolve) => {
    completeFirst = resolve;
  });
  const task = { id: "review", title: "Check changes", status: "completed" };
  const load = vi
    .fn<() => Promise<Value[]>>()
    .mockReturnValueOnce(first)
    .mockResolvedValue([task]);
  const view = fixture({ aiTodosLoad: load });
  await view.findByText("Ask Terax anything");
  view.publish([step, todoResult]);
  await view.findByText("1/1");
  completeFirst([{ ...task, status: "pending" }]);
  await first;
  flush();
  expect(view.getByText("1/1")).toBeDefined();
  expect(load).toHaveBeenCalledTimes(2);
});

it("keeps the latest todo error when the initial read rejects last", async () => {
  let rejectFirst!: (error: Error) => void;
  const first = new Promise<Value[]>((_, reject) => {
    rejectFirst = reject;
  });
  const load = vi
    .fn<() => Promise<Value[]>>()
    .mockReturnValueOnce(first)
    .mockRejectedValueOnce(new Error("Could not reload tasks"));
  const view = fixture({ aiTodosLoad: load });
  await view.findByText("Ask Terax anything");
  view.publish([step, todoResult]);
  await view.findByText("Could not reload tasks");
  rejectFirst(new Error("Initial read failed"));
  await expect(first).rejects.toThrow("Initial read failed");
  flush();
  expect(view.queryByText("Initial read failed")).toBeNull();
  expect(view.getByText("Could not reload tasks")).toBeDefined();
  expect(load).toHaveBeenCalledTimes(2);
});

it("keeps native todos scoped to the visible session when a load arrives late", async () => {
  let completeFirst!: (items: Value[]) => void;
  const first = new Promise<Value[]>((resolve) => {
    completeFirst = resolve;
  });
  const load = vi
    .fn(
      async (id: string): Promise<Value[]> => [
        { id: "same", title: `Todo for ${id}`, status: "pending" },
      ],
    )
    .mockReturnValueOnce(first);
  const view = fixture({ aiTodosLoad: load });
  await view.findByText("Ask Terax anything");
  expect(load).toHaveBeenCalledExactlyOnceWith(TEST_SESSION);

  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(await screen.findByRole("button", { name: "Earlier chat" }));
  await view.findByText(`Todo for ${OTHER_SESSION}`);
  completeFirst([{ id: "same", title: "Stale result", status: "completed" }]);
  await first;
  flush();
  expect(view.queryByText("Stale result")).toBeNull();
  expect(view.getByText(`Todo for ${OTHER_SESSION}`)).toBeDefined();
  expect(view.getByText("0/1")).toBeDefined();

  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(await screen.findByRole("button", { name: "Current chat" }));
  await view.findByText(`Todo for ${TEST_SESSION}`);
  expect(view.queryByText(`Todo for ${OTHER_SESSION}`)).toBeNull();
  expect(load.mock.calls).toEqual([
    [TEST_SESSION],
    [OTHER_SESSION],
    [TEST_SESSION],
  ]);
});

it("restores a draft after a preparation error before the user message was saved", async () => {
  const view = fixture({
    aiStartTurn: vi.fn().mockRejectedValue("Provider credentials unavailable"),
  });
  await view.findByText("Ask Terax anything");
  const input = view.getByRole("textbox", {
    name: "Message",
  }) as HTMLTextAreaElement;
  fireEvent.input(input, { target: { value: "Keep my prompt" } });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  await view.findByText("Provider credentials unavailable");
  await waitFor(() => expect(input.value).toBe("Keep my prompt"));
  expect(view.queryByRole("button", { name: "Stop" })).toBeNull();
});

it("retries a saved failed user turn by ID without resending the old message", async () => {
  const view = fixture();
  view.setHistory([{ ...user, teraxTurnError: "Temporary provider error" }]);
  await view.findByText("Temporary provider error");
  fireEvent.click(view.getByRole("button", { name: "Retry" }));
  expect(view.client.aiStartTurn).toHaveBeenCalledWith(
    expect.objectContaining({
      retryUserId: user.id,
      text: "",
      attachments: [],
    }),
  );
});

it("shows native usage and a priced session", async () => {
  const view = fixture({ models: () => [{ id: "gpt-5.6", name: "GPT 5.6" }] });
  await view.findByText("Ask Terax anything");
  fireEvent.click(view.getByRole("button", { name: "Model" }));
  fireEvent.click(await screen.findByRole("button", { name: "GPT 5.6" }));
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Usage test" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  view.setHistory([
    {
      id: "previous",
      role: "assistant",
      metadata: {
        usage: {
          inputTokens: 10_000,
          outputTokens: 2_000,
          cachedInputTokens: 1_000,
        },
      },
      parts: [{ type: "text", text: "Earlier result" }],
    },
    user,
  ]);
  view.publish([
    step,
    delta("Done"),
    {
      type: "wire",
      value: {
        type: "usage",
        data: { inputTokens: 1000, outputTokens: 200, cachedInputTokens: 100 },
      },
    },
  ]);
  fireEvent.click(
    await view.findByRole("button", { name: "Model context usage" }),
  );
  await screen.findByRole("dialog", { name: "Model context usage" });
  expect(screen.getByText("Last request")).toBeDefined();
  expect(screen.getByText("10%")).toBeDefined();
  expect(screen.getByText("Session cost")).toBeDefined();
  expect(screen.getByText("11K")).toBeDefined();
  expect(screen.getByText("$0.12")).toBeDefined();
});

it("sizes the meter with the endpoint's limit", async () => {
  const view = fixture(
    { models: () => [{ id: "compat-ep", name: "Custom endpoint" }] },
    undefined,
    {
      settings: {
        defaultModelId: "compat-ep",
        customEndpoints: [
          {
            id: "ep",
            name: "Custom endpoint",
            baseURL: "https://api.example.com/v1",
            modelId: "llama-3.3-70b",
            contextLimit: 10_000,
          },
        ],
      } as Settings_Serialize,
    },
  );
  await view.findByText("Ask Terax anything");
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Measure context" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  view.publish([
    step,
    delta("Done"),
    {
      type: "wire",
      value: {
        type: "usage",
        data: { inputTokens: 5_000, outputTokens: 10, cachedInputTokens: 0 },
      },
    },
  ]);
  await waitFor(() =>
    expect(
      view.getByRole("button", { name: "Model context usage" }).textContent,
    ).toContain("50%"),
  );
});

it("offers the terminal action for a settled shell fence when a terminal is available", async () => {
  const run = vi.fn();
  const view = fixture({}, run);
  await view.findByText("Ask Terax anything");
  const code = "echo hello";
  view.setHistory([
    user,
    {
      id: "native",
      role: "assistant",
      parts: [{ type: "text", text: ["```sh", code, "```"].join("\n") }],
    },
  ]);
  view.publish([step], { status: "finished" });
  fireEvent.click(
    await view.findByRole("button", { name: "Insert into active terminal" }),
  );
  expect(run).toHaveBeenCalledExactlyOnceWith(code);
  await view.findByRole("button", { name: "Sent" });
});

it("lets users configure a keyless provider or manage agent profiles", async () => {
  const onOpenSettings = vi.fn();
  const view = fixture(
    {
      models: () => [
        {
          id: "locked",
          name: "Locked Model",
          provider: "OpenAI",
          providerId: "openai",
        },
      ],
    },
    undefined,
    { onOpenSettings, providerAvailable: () => false },
  );
  await view.findByText("Ask Terax anything");
  fireEvent.click(view.getByRole("button", { name: "Model" }));
  const search = await screen.findByRole("searchbox", {
    name: "Search models",
  });
  expect(screen.queryByRole("button", { name: "Add OpenAI key" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "OpenAI" }));
  flush();
  expect(screen.getByRole("button", { name: "Add OpenAI key" })).toBeDefined();
  fireEvent.keyDown(search, { key: "Enter" });
  expect(onOpenSettings).toHaveBeenCalledWith("models");
  expect(view.client.settingsUpdate).not.toHaveBeenCalled();
  fireEvent.click(view.getByRole("button", { name: "Assistant profile" }));
  expect(await screen.findByText("Built-in")).toBeDefined();
  fireEvent.click(screen.getByRole("menuitem", { name: /Manage personas/ }));
  expect(onOpenSettings).toHaveBeenCalledWith("assistant");
});

it("keeps a turn observable when hidden and brings its background approval forward", async () => {
  const [visible, setVisible] = createSignal(true);
  const onApprovalPending = vi.fn(() => setVisible(true));
  const onAgentStatus = vi.fn();
  const view = fixture({}, undefined, {
    get visible() {
      return visible();
    },
    onApprovalPending,
    onAgentStatus,
  });
  await view.findByText("Ask Terax anything");
  fireEvent.input(view.getByRole("textbox", { name: "Message" }), {
    target: { value: "Start a turn" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  await view.findByRole("button", { name: "Stop" });
  fireEvent.click(view.getByRole("button", { name: "Switch session" }));
  fireEvent.click(await screen.findByRole("button", { name: "Earlier chat" }));
  await view.findByText("From migrated history");
  setVisible(false);
  flush();

  view.setHistory([user, { id: "native", role: "assistant", parts: [tool] }]);
  view.publish([], {
    first: 7,
    pending: { id: "approval", toolCallId: "call" },
  });
  await view.findByRole("button", { name: "Deny" });
  expect(view.client.aiSessionSetActive).toHaveBeenLastCalledWith(TEST_SESSION);
  expect(onApprovalPending).toHaveBeenCalledOnce();
  expect(onAgentStatus).toHaveBeenCalledWith({ label: "Awaiting approval" });
});

it("keeps the keyboard in the message after sending", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const input = view.getByRole("textbox", { name: "Message" });
  fireEvent.input(input, { target: { value: "Send this" } });
  flush();
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(view.client.aiStartTurn).toHaveBeenCalledWith(
    expect.objectContaining({ text: "Send this" }),
  );
  expect(document.activeElement).toBe(input);
});

it.each(["/", "#"])(
  "completes %s commands without duplicating text after the caret",
  async (prefix) => {
    const view = fixture();
    await view.findByText("Ask Terax anything");
    const input = view.getByRole("textbox", {
      name: "Message",
    }) as HTMLTextAreaElement;
    input.focus();
    const draft = `${prefix}plan later\n𠮷田`;
    fireEvent.input(input, { target: { value: draft } });
    input.setSelectionRange(3, 3);
    fireEvent.keyUp(input, { key: "ArrowLeft" });
    await view.findByRole("option", { name: `${prefix}plan · Plan mode` });
    fireEvent.keyDown(input, { key: "Tab" });
    flush();
    expect(input.value).toBe(draft);
    expect(input.selectionStart).toBe(5);
    expect(input.selectionEnd).toBe(5);
    fireEvent.select(input);
    flush();
    expect(view.queryByRole("listbox")).toBeNull();
    expect(view.client.aiStartTurn).not.toHaveBeenCalled();
  },
);

it.each([true, false])(
  "keeps the submitted draft in sync with native completion (input event %s)",
  async (dispatchInput) => {
    const view = fixture();
    await view.findByText("Ask Terax anything");
    const input = view.getByRole("textbox", {
      name: "Message",
    }) as HTMLTextAreaElement;
    input.focus();
    fireEvent.input(input, { target: { value: "/clauzzz later" } });
    input.setSelectionRange(5, 5);
    fireEvent.keyUp(input, { key: "ArrowLeft" });
    const choice = await view.findByRole("option", {
      name: /Delegate to Claude Code/,
    });
    const insert = vi.fn((_command: string, _showUI: boolean, text: string) => {
      expect(input.selectionStart).toBe(0);
      expect(input.selectionEnd).toBe(8);
      input.setRangeText(text, 0, 8, "end");
      if (dispatchInput) fireEvent.input(input, { inputType: "insertText" });
      return true;
    });
    Object.defineProperty(document, "execCommand", {
      configurable: true,
      value: insert,
    });
    try {
      fireEvent.click(choice);
      flush();
    } finally {
      Reflect.deleteProperty(document, "execCommand");
    }
    expect(insert).toHaveBeenCalledWith("insertText", false, "/claude-code");
    expect(input.value).toBe("/claude-code later");
    expect(view.queryByRole("listbox")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(view.client.aiStartTurn).toHaveBeenCalledWith(
        expect.objectContaining({ text: "/claude-code later" }),
      ),
    );
  },
);

it("keeps a later focus change after accepting a command", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const input = view.getByRole("textbox", {
    name: "Message",
  }) as HTMLTextAreaElement;
  input.focus();
  fireEvent.input(input, { target: { value: "/pl" } });
  fireEvent.click(
    await view.findByRole("option", { name: "/plan · Plan mode" }),
  );
  flush();
  const next = view.getByRole("button", { name: "Attach files" });
  next.focus();
  await new Promise((resolve) => requestAnimationFrame(resolve));
  expect(document.activeElement).toBe(next);
  expect(input.value).toBe("/plan ");
});

it("handles plan commands locally and forwards ordinary text once", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const input = view.getByRole("textbox", {
    name: "Message",
  }) as HTMLTextAreaElement;
  for (const [command, enabled] of [
    ["/plan ", true],
    ["#PLAN off", false],
    ["#plan ", true],
    ["/plan exit", false],
  ] as const) {
    fireEvent.input(input, { target: { value: command } });
    flush();
    fireEvent.keyDown(input, { key: "Enter" });
    flush();
    expect(input.value).toBe("");
    expect(!!view.queryByText("Plan mode")).toBe(enabled);
    expect(view.client.aiStartTurn).not.toHaveBeenCalled();
  }
  fireEvent.input(input, { target: { value: "explain /plan please" } });
  flush();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(view.client.aiStartTurn).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ text: "explain /plan please", planMode: false }),
  );
});

it("opens the slash and file pickers from the caret and removes an escaped file query", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const input = view.getByRole("textbox", {
    name: "Message",
  }) as HTMLTextAreaElement;
  fireEvent.input(input, { target: { value: "/pla later" } });
  input.setSelectionRange(4, 4);
  fireEvent.keyUp(input, { key: "ArrowLeft" });
  await view.findByRole("option", { name: "/plan · Plan mode" });
  input.setSelectionRange(input.value.length, input.value.length);
  fireEvent.keyUp(input, { key: "End" });
  flush();
  expect(view.queryByRole("listbox")).toBeNull();

  fireEvent.input(input, { target: { value: "Show @src now" } });
  input.setSelectionRange(9, 9);
  fireEvent.keyUp(input, { key: "ArrowLeft" });
  await view.findByRole("listbox");
  fireEvent.keyDown(input, { key: "Escape" });
  flush();
  expect(input.value).toBe("Show  now");
  expect(view.queryByRole("listbox")).toBeNull();
});

it("opens the file picker directly and sends a selected text file as an attachment", async () => {
  const view = fixture();
  await view.findByText("Ask Terax anything");
  const hidden =
    view.container.querySelector<HTMLInputElement>("input[type=file]");
  if (!hidden) throw new Error("Missing file input");
  const click = vi.spyOn(hidden, "click").mockImplementation(() => {});
  fireEvent.click(view.getByRole("button", { name: "Attach files" }));
  expect(click).toHaveBeenCalledOnce();
  expect(hidden.accept).toContain(".ts");
  const file = new File(["export {};"], "example.ts", { type: "text/plain" });
  fireEvent.change(hidden, { target: { files: [file] } });
  await view.findByText("example.ts");
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  expect(view.client.aiStartTurn).toHaveBeenCalledWith(
    expect.objectContaining({
      attachments: [
        {
          kind: "text",
          name: "example.ts",
          mediaType: "text/plain",
          text: "export {};",
        },
      ],
    }),
  );
});

it("caps the multiline composer height and refocuses when a turn ends", async () => {
  vi.stubGlobal("CSS", { supports: () => false });
  let finish!: () => void;
  const start = vi.fn(
    () =>
      new Promise<Awaited<ReturnType<ChatClient["aiStartTurn"]>>>((resolve) => {
        finish = () =>
          resolve({ steps: 1, hitStepCap: false, finishReason: "stop" });
      }),
  );
  const view = fixture({ aiStartTurn: start });
  await view.findByText("Ask Terax anything");
  const input = view.getByRole("textbox", { name: "Message" });
  Object.defineProperty(input, "scrollHeight", { value: 240 });
  fireEvent.input(input, { target: { value: "First line\nSecond line" } });
  flush();
  expect(input.style.height).toBe("160px");
  fireEvent.click(view.getByRole("button", { name: "Send" }));
  const stop = await view.findByRole("button", { name: "Stop" });
  stop.focus();
  expect(document.activeElement).toBe(stop);
  finish();
  await view.findByRole("button", { name: "Send" });
  expect(document.activeElement).toBe(input);
});
