import BellCard from "@/features/header/BellCard";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  githubRepository: vi.fn(),
  attentionSeen: vi.fn(),
  attentionSkip: vi.fn(),
  attentionUndo: vi.fn(),
  attentionDismiss: vi.fn(),
  attentionMute: vi.fn(),
  backgroundDecide: vi.fn(),
  orchAnswerPrompt: vi.fn(),
  orchOpenTerminal: vi.fn(),
  agentDecisionRespond: vi.fn(),
  agentSessionsWatch: vi.fn(),
  agentSessionOpen: vi.fn(),
  agentHooksStatus: vi.fn(),
}));
const topics = vi.hoisted(() => ({
  read: (_name: string): unknown => undefined,
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return topics.read(name);
    },
  }),
}));

type Fields = Record<string, unknown>;
const pane = (id: number) => ({
  kind: "pane",
  tabId: id,
  leafId: id,
  ptyId: id,
});
const line = (id: number, patch: Fields = {}) => ({
  id: `claude:s${id}`,
  subject: `claude:s${id}`,
  projectRoot: "/code/harbor",
  group: "new",
  kind: "finished",
  version: 4,
  at: Date.now() - 12 * 6e4,
  text: "All checks pass.",
  says: "provider",
  clauses: [],
  target: pane(id),
  tabId: id,
  sinceSeen: 1,
  muted: false,
  ...patch,
});
const terminal = (id: number, session: Fields = {}) => ({
  ptyId: id,
  leafId: id,
  tabId: id,
  activity: "idle",
  title: `Task ${id}`,
  session: {
    ptyId: id,
    agent: "claude",
    state: "done",
    waitingReason: null,
    sessionId: `s${id}`,
    cwd: "/code/harbor",
    subagents: {},
    pendingPermissions: [],
    startedAt: 1,
    stateSince: 1,
    ...session,
  },
});
const flag = {
  group: "needs",
  kind: "needsYou",
  says: "agent",
  text: "Keep the coupon field?",
};

async function show(attention: Fields, extra: Fields = {}) {
  const [state, setState] = createSignal<Fields>(attention);
  const all: Fields = {
    agents: { 1: terminal(1), 2: terminal(2), 3: terminal(3) },
    "agents:found": { scanning: false, sessions: [] },
  };
  Object.defineProperties(all, Object.getOwnPropertyDescriptors(extra));
  topics.read = (name) =>
    name === "attention"
      ? {
          seq: 9,
          awaySince: null,
          needsCount: 0,
          lines: [],
          working: [],
          quiet: [],
          unchecked: [],
          ...state(),
        }
      : all[name];
  const onLand = vi.fn(async () => {});
  const onOpenTab = vi.fn();
  const onClose = vi.fn();
  render(() => (
    <BellCard onLand={onLand} onOpenTab={onOpenTab} onClose={onClose} />
  ));
  flush();
  const root = screen.getByRole("region", { name: "For you" });
  return { root, setState, onLand, onOpenTab, onClose };
}
const row = (name: RegExp | string) => screen.getByRole("button", { name });

beforeEach(() => {
  vi.resetAllMocks();
  for (const command of Object.values(native)) command.mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("is calm when nothing needs the person", async () => {
  const { root } = await show({ quiet: ["/code/harbor", "/code/lantern"] });
  expect(root.textContent).toBe("All caught up");
});

it("says what needs the person in the engine's order and number", async () => {
  const { root } = await show({
    needsCount: 2,
    lines: [
      line(1, {
        ...flag,
        sinceSeen: 4,
        clauses: [
          { kind: "ready", at: 1, text: "Try it.", says: "agent" },
          { kind: "finished", at: 1, text: "<b>Done</b>", says: "provider" },
          { kind: "workersBack", at: 1, text: "2", says: "provider" },
        ],
      }),
      line(2, { group: "needs", kind: "lost", text: "Session lost" }),
      line(3),
    ],
    working: [
      { key: "claude:s1", name: "claude", since: Date.now() - 9 * 6e4 },
    ],
  });
  expect(screen.getByRole("heading", { name: "Needs you 2" })).toBeDefined();
  expect(row(/^Task 1, /).textContent).toBe(
    "Task 112mKeep the coupon field?Try it.<b>Done</b>harbor · 4 new answers · 2 workers back",
  );
  expect(row(/^Task 2, /).textContent).toContain("This session was lost");
  expect(row(/^Task 3, /).textContent).toContain("All checks pass.");
  expect(root.textContent).not.toContain("All caught up");
  expect(root.textContent).toContain("WorkingTask 19m");
});

it("puts everything unchecked in the past and never calls it calm", async () => {
  const at = new Date().setHours(0, 1);
  const { root } = await show({
    unchecked: ["claude:s1", "claude:s2", "codex:gone"],
    lines: [
      line(1, { ...flag, at, target: { kind: "session", key: "claude:s1" } }),
      line(2, { at, text: "", target: { kind: "session", key: "claude:s2" } }),
    ],
  });
  expect(root.textContent).toContain("Not checked yet");
  expect(row(/^Task 1, /).textContent).toContain("Keep the coupon");
  expect(row(/^Task 1, Said: /)).toBeDefined();
  expect(row(/^Task 2, /).textContent).toContain("Had finished");
  expect(root.textContent).toContain("Codex session");
  expect(root.textContent).not.toMatch(/Needs you|Nothing needs|All caught up/);
  expect(native.agentSessionsWatch).toHaveBeenCalledWith(true);
});

it("lands in the session and only then marks the answer as seen", async () => {
  const { onLand, onClose } = await show({ lines: [line(1)] });
  let arrive = () => {};
  onLand.mockReturnValue(
    new Promise<void>((resolve) => {
      arrive = resolve;
    }),
  );
  await new Promise((resolve) => setTimeout(resolve, 450));
  row(/^Task 1, /).click();
  expect(onLand).toHaveBeenCalledWith(1, 1);
  expect(native.attentionSeen).not.toHaveBeenCalled();
  arrive();
  await vi.waitFor(() =>
    expect(native.attentionSeen).toHaveBeenCalledWith("claude:s1", 4),
  );
  expect(onClose).toHaveBeenCalledOnce();
});

it("goes nowhere when the pane now belongs to something else", async () => {
  const moved = { ...terminal(1), tabId: 7 };
  const { root, onLand, onClose } = await show(
    { lines: [line(1)] },
    { agents: { 1: moved } },
  );
  const first = row(/^Task 1, /);
  first.focus();
  fireEvent.keyDown(first, { key: "Enter" });
  await Promise.resolve();
  flush();
  expect(root.textContent).toContain("This session has moved or ended.");
  expect(onLand).not.toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();
  expect(native.attentionSeen).not.toHaveBeenCalled();
});

it("shows the result in place when a session has no terminal", async () => {
  native.orchOpenTerminal.mockRejectedValue({ code: "agent_unavailable" });
  const target = { kind: "agent", agent: "a" };
  const { root } = await show(
    { lines: [line(1, { id: "a", subject: "a", target, tabId: null })] },
    {
      "orchestration:agents": {
        a: {
          id: "a",
          kind: "codex",
          name: "Docs",
          phase: "idle",
          observed: { kind: "live" },
          surface: { kind: "headless" },
          cwd: "/code/harbor",
          lastResult: {
            turn: 1,
            status: "completed",
            preview: "The whole answer",
          },
        },
      },
    },
  );
  const docs = row(/^Docs, /);
  docs.focus();
  fireEvent.keyDown(docs, { key: "Enter" });
  await vi.waitFor(() =>
    expect(root.textContent).toContain("The whole answer"),
  );
  expect(native.attentionSeen).not.toHaveBeenCalled();
});

it("skips by key with the drawn sequence and takes it back", async () => {
  native.attentionSkip.mockResolvedValue(42);
  const { root } = await show({ lines: [line(1), line(2)] });
  const first = row(/^Task 1, /);
  first.focus();
  const heard = vi.fn();
  document.addEventListener("keydown", heard);
  fireEvent.keyDown(first, { key: "s" });
  expect(native.attentionSkip).toHaveBeenCalledWith(
    { kind: "line", id: "claude:s1" },
    9,
  );
  await vi.waitFor(() => expect(root.textContent).toContain("Skipped."));
  fireEvent.keyDown(first, { key: "S", shiftKey: true });
  expect(native.attentionSkip).toHaveBeenLastCalledWith({ kind: "all" }, 9);
  await vi.waitFor(() => {
    flush();
    expect(root.textContent).toContain("Skipped 2.");
  });
  fireEvent.keyDown(first, { key: "u" });
  flush();
  expect(native.attentionUndo).toHaveBeenCalledWith(42);
  expect(root.textContent).not.toContain("Skipped");
  fireEvent.keyDown(first, { key: "ArrowDown" });
  expect(document.activeElement).toBe(row(/^Task 2, /));
  expect(heard).not.toHaveBeenCalled();
  fireEvent.keyDown(first, { key: "x" });
  fireEvent.keyDown(first, { key: "c", metaKey: true });
  expect(heard).toHaveBeenCalledTimes(2);
  document.removeEventListener("keydown", heard);
});

it("offers the undo for ten seconds", async () => {
  vi.useFakeTimers();
  native.attentionSkip.mockResolvedValue(42);
  const { root } = await show({ lines: [line(1)] });
  const skipAll = screen.getByRole("button", { name: "Skip all" });
  // Not a Mac here, so its keys are named as on Windows and Linux.
  expect(skipAll.title).toBe("Skip all (Shift+S)");
  skipAll.click();
  await vi.advanceTimersByTimeAsync(9900);
  flush();
  expect(root.textContent).toContain("Skipped.");
  await vi.advanceTimersByTimeAsync(200);
  flush();
  expect(root.textContent).not.toContain("Skipped.");
});

it("never skips or dismisses what blocks, but dismisses a flag and mutes it", async () => {
  const { root } = await show({
    needsCount: 2,
    lines: [
      line(1, { group: "needs", kind: "question", text: "Which one?" }),
      line(2, { ...flag, id: "claude:s2#5" }),
    ],
  });
  const asked = row(/^Task 1, /);
  for (const key of ["s", "Backspace"]) fireEvent.keyDown(asked, { key });
  flush();
  expect(root.textContent).toContain("This stays until it is answered.");
  expect(native.attentionSkip).not.toHaveBeenCalled();
  expect(native.attentionDismiss).not.toHaveBeenCalled();
  fireEvent.keyDown(asked, { key: "m" });
  expect(native.attentionMute).not.toHaveBeenCalled();
  const flagged = row(/^Task 2, /);
  fireEvent.keyDown(flagged, { key: "Delete" });
  expect(native.attentionDismiss).toHaveBeenCalledWith("claude:s2#5");
  fireEvent.keyDown(flagged, { key: "m" });
  flush();
  expect(native.attentionMute).toHaveBeenCalledWith("claude:s2", true);
  fireEvent.keyDown(flagged, { key: "u" });
  expect(native.attentionMute).toHaveBeenLastCalledWith("claude:s2", false);
});

it("answers an approval in the line, and Enter opens instead of allowing", async () => {
  native.agentDecisionRespond.mockResolvedValue(true);
  const request = {
    requestId: "r",
    tool: "Bash",
    inputPreview: "pnpm install",
    suggestions: [],
    at: 1,
  };
  const { onLand } = await show(
    {
      needsCount: 1,
      lines: [
        line(1, { group: "needs", kind: "approval", text: "pnpm install" }),
      ],
    },
    {
      agents: {
        1: terminal(1, {
          state: "needs-approval",
          pendingPermissions: [request],
        }),
      },
    },
  );
  const card = document.querySelector<HTMLElement>('[data-line="claude:s1"]');
  card?.focus();
  fireEvent.keyDown(card as HTMLElement, { key: "Enter" });
  expect(onLand).toHaveBeenCalledWith(1, 1);
  expect(native.agentDecisionRespond).not.toHaveBeenCalled();
  await new Promise((resolve) => setTimeout(resolve, 450));
  row("Allow once").click();
  expect(native.agentDecisionRespond).toHaveBeenCalledWith("r", {
    behavior: "allow",
  });
});

it("never lets a click or an answer for one request reach the next", async () => {
  const worker = {
    id: "ag_1",
    provider: "codex",
    name: "Tests",
    parent: null,
    cwd: "/code/harbor",
    surface: { kind: "headless" },
    observed: { kind: "live" },
    phase: "needsApproval",
    startedAt: 1,
    phaseSince: 1,
  };
  const ask = (id: string, prompt: Fields, choices: string[]) => ({
    id,
    agent: "ag_1",
    at: 1,
    choices,
    prompt,
  });
  const command = (text: string) => ({ kind: "command", command: text });
  const [prompts, setPrompts] = createSignal<Fields>({});
  const waiting = (id: string) => ({
    needsCount: 1,
    lines: [
      line(1, {
        id,
        subject: "ag_1",
        group: "needs",
        kind: "approval",
        target: { kind: "prompt", agent: "ag_1", prompt: id },
        tabId: null,
      }),
    ],
  });
  setPrompts({ p1: ask("p1", command("ls"), ["allow", "deny"]) });
  flush();
  const { setState } = await show(waiting("p1"), {
    "orchestration:agents": { ag_1: worker },
    get "orchestration:prompts"() {
      return prompts();
    },
  });
  const next = (id: string, prompt: Fields, choices: string[]) => {
    setPrompts({ [id]: ask(id, prompt, choices) });
    setState(waiting(id));
    flush();
  };
  await new Promise((resolve) => setTimeout(resolve, 450));
  const held = row("Allow once");
  next("p2", command("rm -rf build"), ["allow", "deny"]);
  held.click();
  expect(held.isConnected).toBe(false);
  row("Allow once").click();
  expect(native.orchAnswerPrompt).not.toHaveBeenCalled();

  next("p3", { kind: "question", text: "Which port?" }, ["answer"]);
  const field = () => screen.getByRole("textbox", { name: "Answer" });
  fireEvent.input(field(), { target: { value: "8080" } });
  field().focus();
  next("p4", { kind: "question", text: "Delete the data?" }, ["answer"]);
  expect((field() as HTMLTextAreaElement).value).toBe("");
  expect(document.activeElement).toBe(field().closest("[data-ask]"));
  fireEvent.keyDown(field(), { key: "Enter" });
  expect(native.orchAnswerPrompt).not.toHaveBeenCalled();
});

it("holds new lines back while the pointer rests on the list", async () => {
  vi.useFakeTimers();
  const { root, setState } = await show({ lines: [line(1)] });
  fireEvent.pointerEnter(root);
  flush();
  setState({ lines: [line(2), line(1)] });
  flush();
  expect(root.textContent).not.toContain("Task 2");
  fireEvent.pointerLeave(root);
  flush();
  expect(root.textContent).toContain("Task 2");
});

const booking = {
  key: "claude:booking",
  provider: "claude",
  sessionId: "booking",
  name: "Booking flow",
  cwd: "/code/harbor",
  projectRoot: "/code/harbor",
  place: "claudeApp",
  presence: "waiting",
  possibleDuplicate: false,
  liveProcessCount: 1,
  action: "reveal",
  parent: null,
};
const seen = (patch: Fields = {}) => ({
  "agents:found": { scanning: false, sessions: [booking], ...patch },
});

it("never claims calm while a session waits outside Terax", async () => {
  const { root, onClose } = await show({}, seen());
  expect(root.textContent).toBe("Waiting elsewhereBooking flowClaude app");
  expect(native.agentSessionsWatch).toHaveBeenCalledWith(true);
  const line = row("Booking flow, waiting, Claude app");
  line.focus();
  await new Promise((resolve) => setTimeout(resolve, 450));
  fireEvent.keyDown(line, { key: "Enter" });
  expect(native.agentSessionOpen).toHaveBeenCalledWith("claude:booking");
  await vi.waitFor(() => expect(onClose).toHaveBeenCalledOnce());
});

it("speaks only for Terax until it has looked outside", async () => {
  const { root } = await show({}, seen({ scanning: true, sessions: [] }));
  expect(root.textContent).toBe("Nothing needs you in Terax");
});

it("names a waiting session once when the engine already lists it", async () => {
  const { root } = await show(
    { needsCount: 1, lines: [line(1, flag)] },
    seen({ sessions: [{ ...booking, key: "claude:s1" }] }),
  );
  expect(root.textContent).toContain("Needs you 1");
  expect(root.textContent).not.toContain("is waiting");
});

it.each([true, false])(
  "answers a background request only through the window (%s)",
  async (allow) => {
    const time = vi.spyOn(performance, "now").mockReturnValue(1000);
    const { root, setState, onLand } = await show({
      needsCount: 1,
      lines: [
        line(4, {
          subject: "background:session",
          group: "needs",
          kind: "approval",
          text: "Review runs in the background and wants to work with other agents.",
          target: {
            kind: "backgroundConsent",
            request: "request",
            name: "Review",
          },
          tabId: null,
        }),
      ],
    });
    expect(root.textContent).toContain(
      "Review runs in the background and wants to work with other agents.",
    );
    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
    await fireEvent.click(row(allow ? "Allow" : "Don't allow"));
    expect(native.backgroundDecide).not.toHaveBeenCalled();
    time.mockReturnValue(1500);
    await fireEvent.click(row(allow ? "Allow" : "Don't allow"));
    expect(native.backgroundDecide).toHaveBeenCalledExactlyOnceWith(
      "request",
      allow,
    );
    expect(onLand).not.toHaveBeenCalled();
    setState({ lines: [], needsCount: 0 });
    flush();
    expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
    time.mockRestore();
  },
);
