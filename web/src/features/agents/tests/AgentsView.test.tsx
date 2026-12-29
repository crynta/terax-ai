import { AgentsView } from "@/features/agents/AgentsView";
import BellCard from "@/features/header/BellCard";
import { closeReview, reviewTarget } from "@/features/review";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  githubRepository: vi.fn(),
  orchOpenTerminal: vi.fn(),
  attentionSeen: vi.fn(),
  attentionSkip: vi.fn(),
  attentionUndo: vi.fn(),
  orchRead: vi.fn(),
  orchAnswerPrompt: vi.fn(),
  orchSend: vi.fn(),
  orchStop: vi.fn(),
  orchRemove: vi.fn(),
  orchContinue: vi.fn(),
  backgroundRevoke: vi.fn(),
  agentDecisionRespond: vi.fn(),
  agentSessionsWatch: vi.fn(),
  agentSessionsMore: vi.fn(),
  agentSessionsSearch: vi.fn(),
  agentSessionsMoreFor: vi.fn(),
  agentSessionOpen: vi.fn(),
  workspaceProjectIcon: vi.fn(),
  settingsUpdate: vi.fn(),
  assetRevoke: vi.fn(),
}));
const topics = vi.hoisted(() => ({
  read: (_name: string): unknown => undefined,
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/features/settings/agents/BellStates", () => ({
  BellStates: () => null,
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return topics.read(name);
    },
  }),
}));

type Fields = Record<string, unknown>;
const result = {
  turn: 1,
  status: "completed",
  preview: "All checks passed",
  truncated: false,
  at: 1,
};
let started = 0;
const agent = (id: string, patch: Fields = {}) => ({
  id,
  kind: "codex",
  name: id,
  model: null,
  effort: null,
  parent: null,
  projectRoot: "/work/app",
  cwd: "/work/app",
  surface: { kind: "headless" },
  phase: "working",
  observed: { kind: "live" },
  startedAt: ++started,
  phaseSince: Date.now(),
  lastResult: null,
  error: null,
  ...patch,
});
const lost = { observed: { kind: "stale", since: 1, reason: "x" } };
const done = { phase: "idle", lastResult: result };
const unread = { ...done, fresh: true };
const prompt = (owner: string, choices: string[], body: Fields) => ({
  id: `p-${owner}`,
  agent: owner,
  choices,
  at: 1,
  prompt: body,
});
const shell = (inputPreview?: string, session: Fields = {}) => ({
  9: {
    ptyId: 9,
    tabId: 2,
    leafId: 3,
    activity: "attention",
    session: {
      agent: "claude",
      state: inputPreview === undefined ? "working" : "needs-approval",
      cwd: "/work/site",
      startedAt: 1,
      stateSince: 1,
      currentTool: null,
      subagents: {},
      pendingPermissions:
        inputPreview === undefined
          ? []
          : [
              {
                requestId: "r",
                tool: "Bash",
                inputPreview,
                suggestions: [{ label: "Always allow rm" }],
                at: 1,
              },
            ],
      ...session,
    },
  },
});
const byId = (items: { id: string }[]) =>
  Object.fromEntries(items.map((item) => [item.id, item]));

/** What the engine would list for these agents. */
function attentionOf(
  agents: Fields[],
  prompts: Fields[],
  terminals: Fields,
): Fields {
  const line = (id: unknown, patch: Fields) => ({
    id: `${id}`,
    subject: `${id}`,
    projectRoot: "/work/app",
    group: "needs",
    version: 2,
    at: Date.now(),
    text: "Input requested",
    says: "provider",
    clauses: [],
    tabId: null,
    sinceSeen: 0,
    muted: false,
    ...patch,
  });
  const lines = [
    ...prompts.map(({ id, agent }) =>
      line(agent, {
        kind: "approval",
        target: { kind: "prompt", agent, prompt: id },
      }),
    ),
    ...Object.values(terminals).flatMap((value) => {
      const { ptyId, tabId, leafId, session } = value as Fields & {
        session: Fields;
      };
      const kind = { "needs-approval": "approval", "needs-input": "question" }[
        `${session.state}`
      ];
      const target = { kind: "pane", ptyId, tabId, leafId };
      return kind
        ? line(`pty:${ptyId}:${session.startedAt}`, { kind, target, tabId })
        : [];
    }),
    ...agents.flatMap(({ id, phase, fresh }) => {
      const target = { kind: "agent", agent: id };
      if (phase === "failed") return line(id, { kind: "failed", target });
      return fresh ? line(id, { group: "new", kind: "finished", target }) : [];
    }),
  ];
  return {
    seq: 1,
    awaySince: null,
    needsCount: lines.filter(({ group }) => group === "needs").length,
    lines,
    working: [],
    quiet: [],
    unchecked: [],
  };
}

let clock = 0;
beforeEach(() => {
  for (const mock of Object.values(native))
    mock.mockReset().mockResolvedValue(null);
  native.agentSessionsWatch.mockReset().mockResolvedValue(null);
  native.agentSessionsSearch.mockResolvedValue({ sessions: [], total: 0 });
  native.agentSessionsMore.mockReset().mockResolvedValue(null);
  native.agentSessionOpen.mockReset().mockResolvedValue(null);
  native.orchOpenTerminal.mockRejectedValue({ code: "agent_unavailable" });
  clock = 1000;
  vi.spyOn(performance, "now").mockImplementation(() => clock);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function view(
  agents: { id: string }[],
  prompts: { id: string }[] = [],
  terminals: Fields = {},
  activeTabId = 1,
  found?: Fields,
  props: Fields = {},
) {
  const [active, setActive] = createSignal(activeTabId);
  const [value, setValue] = createSignal<Fields>({
    "orchestration:agents": byId(agents),
    "orchestration:prompts": byId(prompts),
    agents: terminals,
    "agents:found": found,
    attention: attentionOf(agents, prompts, terminals),
    settings: {},
  });
  topics.read = (name) => value()[name];
  const onActivate = vi.fn();
  const onLand = vi.fn(async () => {});
  render(() => (
    <AgentsView
      onOpenTab={vi.fn()}
      {...props}
      activeTabId={active()}
      onActivate={onActivate}
      onLand={onLand}
      renderIcon={() => <i />}
    />
  ));
  flush();
  return {
    onActivate,
    onLand,
    show(tab: number) {
      setActive(tab);
      flush();
    },
    set(topic: string, next: unknown) {
      setValue((old) => ({ ...old, [topic]: next }));
      flush();
    },
    update(next: { id: string }[], asks: { id: string }[] = prompts) {
      setValue((old) => ({
        ...old,
        "orchestration:agents": byId(next),
        "orchestration:prompts": byId(asks),
        attention: attentionOf(next, asks, terminals),
      }));
      flush();
    },
  };
}
/** The list with the open bell beside it. */
function both(...args: Parameters<typeof view>) {
  const ui = view(...args);
  render(() => (
    <BellCard
      onLand={ui.onLand}
      onOpenTab={vi.fn()}
      onClose={vi.fn()}
      {...args[5]}
    />
  ));
  flush();
  return ui;
}
const settle = async () => {
  await new Promise((resolve) => setTimeout(resolve));
  flush();
};
const click = async (target: HTMLElement) => {
  fireEvent.click(target);
  await settle();
};
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const press = (name: string | RegExp) => click(button(name));
const row = (name: string) =>
  within(sessions()).getByRole("button", { name: new RegExp(`^${name}, `) });
/** A row action, which sits beside the row's own button. */
const act = (name: string, action: string | RegExp) =>
  click(
    within(row(name).parentElement as HTMLElement).getByRole("button", {
      name: action,
    }),
  );
const actions = () =>
  [...document.querySelectorAll("fieldset button")].map(
    (item) => item.textContent,
  );
const sessions = () => document.querySelector(".agents > ul") as HTMLElement;
const names = () =>
  [...sessions().querySelectorAll("[data-row]")].map(
    (item) =>
      item.getAttribute("aria-label")?.split(",")[0] ?? item.textContent,
  );
const cards = () => document.querySelectorAll(".agent-card").length;

describe("needs you", () => {
  const ask = (id: string, patch: Fields = {}) =>
    agent(id, { phase: "needsApproval", ...patch });

  it("stays out of the list, whose row says only that it waits", () => {
    view(
      [ask("helper"), agent("Report", unread)],
      [prompt("helper", ["allow"], { kind: "command", command: "ls" })],
    );
    expect(screen.queryByRole("region", { name: "For you" })).toBeNull();
    expect(cards()).toBe(0);
    expect(screen.queryByText("Allow once")).toBeNull();
    expect(names()).toEqual(["Report", "helper"]);
    expect(row("helper").textContent).toContain("Waiting");
    expect(row("Report").textContent).toContain("Done");
  });

  it("leads from a waiting row to its question in the bell, or to its terminal", async () => {
    const onAnswer = vi.fn();
    const surface = { kind: "pane", ptyId: 7, tabId: 5, leafId: 9 };
    const { onActivate } = view(
      [ask("headless"), ask("visible", { surface })],
      [prompt("headless", ["deny"], { kind: "command", command: "ls" })],
      {},
      1,
      undefined,
      { onAnswer },
    );
    await click(row("headless"));
    expect(onAnswer).toHaveBeenCalledExactlyOnceWith("headless");
    expect(native.orchOpenTerminal).not.toHaveBeenCalled();
    await click(row("visible"));
    expect(onActivate).toHaveBeenCalledExactlyOnceWith(5, 9);
    expect(onAnswer).toHaveBeenCalledOnce();
  });

  it("shows a worker's request with its lead, and only its state below", () => {
    both(
      [agent("boss"), ask("helper", { parent: "boss" })],
      [prompt("helper", ["allow", "deny"], { kind: "command", command: "ls" })],
    );
    const card = screen.getByRole("group", { name: /helper.*boss/ });
    expect(card.textContent).toContain("Wants to run a command");
    expect(card.querySelector("pre")?.textContent).toBe("ls");
    expect(row("helper").textContent).toBe(
      "helperWants to run a commandWaiting",
    );
    expect(row("helper").closest(".agent")?.querySelector("pre")).toBeNull();
  });

  it("names the verified terminal lead on a worker decision before and after a link", () => {
    const worker = ask("Reviewer", { parent: "codex:thread" });
    const ui = both(
      [worker],
      [prompt("Reviewer", ["deny"], { kind: "command", command: "ls" })],
      shell(undefined, {
        agent: "codex",
        sessionId: "thread",
        lastPrompt: "Look at rates",
      }),
    );
    ui.set("agents", {
      9: {
        ...shell(undefined, { agent: "codex", sessionId: "thread" })[9],
        title: "Inspect rates",
      },
    });
    expect(
      screen.getByRole("group", { name: /Reviewer.*Inspect rates/ }),
    ).toBeTruthy();
    ui.update([
      agent("lead", { name: "Linked lead" }),
      ask("Reviewer", { parent: "lead" }),
    ]);
    expect(
      screen.getByRole("group", { name: /Reviewer.*Linked lead/ }),
    ).toBeTruthy();
  });

  it("shows the whole command and only the choices the prompt carries", async () => {
    const command = `cargo test ${"--flag ".repeat(200)}end`;
    both(
      [ask("whole")],
      [prompt("whole", ["allow", "deny"], { kind: "command", command })],
    );
    expect(document.querySelector("pre")?.textContent).toBe(command);
    expect(actions()).toEqual(["Allow once", "Deny"]);
    expect(screen.queryByRole("textbox")).toBeNull();
    await press("Allow once");
    expect(native.orchAnswerPrompt).not.toHaveBeenCalled();
    clock += 500;
    await press("Allow once");
    expect(native.orchAnswerPrompt).toHaveBeenCalledWith("p-whole", {
      kind: "allow",
    });
  });

  it("ignores a second click that lands on the card that moved up", async () => {
    const body = { kind: "command", command: "ls" };
    const second = prompt("second", ["deny"], body);
    const { update } = both(
      [ask("first"), ask("second")],
      [prompt("first", ["deny"], body), second],
    );
    clock += 5000;
    update([agent("first"), ask("second")], [second]);
    await press("Deny");
    expect(native.orchAnswerPrompt).not.toHaveBeenCalled();
    clock += 500;
    await press("Deny");
    expect(native.orchAnswerPrompt).toHaveBeenCalledOnce();
  });

  it("shows the answers in a fixed order", () => {
    both(
      [ask("sorted")],
      [
        prompt("sorted", ["allow", "allowForSession", "deny"], {
          kind: "command",
          command: "ls",
        }),
      ],
    );
    expect(actions()).toEqual(["Allow once", "Deny", "Allow for this session"]);
  });

  it("offers no text answer or option unless the prompt allows it", () => {
    const body = { kind: "question", text: "Which?", options: ["A"] };
    both([ask("mute")], [prompt("mute", ["deny"], body)]);
    expect(actions()).toEqual(["Deny"]);
    expect(
      screen.queryByRole("button", { name: "Write an answer" }),
    ).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("opens a text field beside options only when asked for", async () => {
    const body = { kind: "question", text: "Which?", options: ["A", "B"] };
    both([ask("pick")], [prompt("pick", ["answer"], body)]);
    expect(actions()).toEqual(["A", "B"]);
    expect(screen.queryByRole("textbox")).toBeNull();
    await press("Write an answer");
    expect(document.activeElement).toBe(screen.getByRole("textbox"));
  });

  it("keeps the text when the engine refuses an answer", async () => {
    native.orchAnswerPrompt.mockRejectedValueOnce({ code: "already_ended" });
    both(
      [ask("quiz")],
      [prompt("quiz", ["answer"], { kind: "question", text: "Which?" })],
    );
    const box = screen.getByRole("textbox", { name: "Answer" });
    fireEvent.input(box, { target: { value: "Unit" } });
    flush();
    fireEvent.keyDown(box, { key: "Enter" });
    await settle();
    expect(native.orchAnswerPrompt).toHaveBeenCalledWith("p-quiz", {
      kind: "answer",
      text: "Unit",
    });
    expect((box as HTMLTextAreaElement).value).toBe("Unit");
    expect(screen.getByText("This has already ended.")).toBeDefined();
  });

  it("offers every answer for a terminal command shown in full", () => {
    both([], [], shell("rm -rf build"));
    expect(actions()).toEqual([
      "Allow once",
      "Deny",
      "Ask in terminal",
      "Always allow rm",
    ]);
  });

  it.each(["rm -rf build…", "bash -c rm… --force", ""])(
    "never offers to allow a shortened terminal command: %j",
    async (preview) => {
      both([], [], shell(preview));
      expect(actions()).toEqual(["Deny", "Ask in terminal"]);
      expect(screen.getByText(/^Shortened/)).toBeDefined();
      clock += 500;
      await press("Deny");
      expect(native.agentDecisionRespond).toHaveBeenCalledWith("r", {
        behavior: "deny",
      });
    },
  );

  it("never offers to allow a shortened request from a Terax agent", () => {
    both(
      [ask("cut")],
      [
        prompt("cut", ["allow", "allowForSession", "deny"], {
          kind: "tool",
          tool: "Bash",
          inputPreview: "rm -rf build…",
        }),
      ],
    );
    expect(actions()).toEqual(["Deny"]);
    expect(screen.getByText(/Not shown in full/)).toBeDefined();
  });

  it("sends the person to a terminal it cannot answer for", async () => {
    const { onLand } = both(
      [],
      [],
      shell("", { state: "needs-input", pendingPermissions: [] }),
    );
    expect(actions()).toEqual([]);
    clock += 500;
    await press(/^Claude session, Waits for your answer/);
    expect(onLand).toHaveBeenCalledWith(2, 3);
  });

  it("keeps focus in the card when its last request goes away", async () => {
    const { update } = both(
      [ask("gone")],
      [prompt("gone", ["deny"], { kind: "command", command: "ls" })],
    );
    button("Deny").focus();
    update([agent("gone")], []);
    await settle();
    expect(document.activeElement).toBe(
      screen.getByRole("region", { name: "For you" }),
    );
  });

  const skipReport = (all: boolean) => {
    let reply!: (token: number) => void;
    native.attentionSkip.mockReturnValue(
      new Promise((resolve) => {
        reply = resolve;
      }),
    );
    const line = within(
      screen.getByRole("region", { name: "For you" }),
    ).getByRole("button", { name: /^Report,/ });
    line.focus();
    fireEvent.keyDown(line, all ? { key: "S", shiftKey: true } : { key: "s" });
    return () => reply(42);
  };

  it.each(["u", "Cmd+Z", "expiry"])(
    "keeps keyboard undo available after the final New row disappears (%s)",
    async (key) => {
      vi.useFakeTimers();
      const { update } = both(
        key === "u"
          ? [agent("Report", unread)]
          : [agent("Report", unread), agent("Review", unread)],
      );
      const reply = skipReport(key !== "u");
      const settleSkip = async () => {
        await vi.advanceTimersByTimeAsync(0);
        flush();
      };
      if (key === "u") {
        update([agent("Report", done)]);
        await settleSkip();
      }
      reply();
      await settleSkip();
      if (key !== "u") update([agent("Report", done)]);
      await settleSkip();
      expect(document.activeElement).toBe(button("Undo"));
      if (key === "expiry") {
        await vi.advanceTimersByTimeAsync(10_001);
        flush();
        expect(native.attentionUndo).not.toHaveBeenCalled();
      } else {
        fireEvent.keyDown(
          button("Undo"),
          key === "u" ? { key } : { key: "z", metaKey: true },
        );
        flush();
        expect(native.attentionUndo).toHaveBeenCalledWith(42);
        expect(screen.queryByRole("searchbox")).toBeNull();
      }
      await settleSkip();
      expect(document.activeElement).toBe(
        screen.getByRole("region", { name: "For you" }),
      );
    },
  );

  it("does not take focus back from a control chosen while skip is pending", async () => {
    const { update } = both([agent("Report", unread)]);
    const reply = skipReport(false);
    update([agent("Report", done)]);
    button("Search sessions").focus();
    reply();
    await settle();
    expect(document.activeElement).toBe(button("Search sessions"));
    await press("Undo");
  });
});

it("says what appears here when there is nothing", () => {
  view([]);
  expect(screen.getByText("No agents yet")).toBeDefined();
});

it("marks the session in the open tab", () => {
  view([agent("other")], [], shell(), 2);
  expect(row("Claude session").getAttribute("aria-current")).toBe("true");
  expect(names()).toEqual(["site", "Claude session", "app1 working"]);
});

it("opens the changes of an agent, with a way back to it while it lives", async () => {
  view([
    agent("busy", { cwd: "/work/tree" }),
    agent("ended", { phase: "stopped", cwd: "/work/old" }),
  ]);
  await act("busy", "Review changes");
  expect(reviewTarget()).toMatchObject({
    folder: "/work/tree",
    agent: { key: "busy", name: "busy" },
    follow: true,
  });
  await act("ended", "Review changes");
  expect(reviewTarget()).toMatchObject({
    folder: "/work/old",
    agent: undefined,
    follow: false,
  });
  cleanup();
  view([], [], shell(), 2);
  await act("Claude session", "Review changes");
  expect(reviewTarget()).toMatchObject({
    folder: "/work/site",
    agent: undefined,
    follow: true,
  });
  closeReview();
});

it("keeps rows still while the pointer is on the list", () => {
  const [a, b] = [agent("hold-a"), agent("hold-b")];
  const { update } = view([a]);
  const list = sessions();
  fireEvent.pointerEnter(list);
  flush();
  update([a, b]);
  expect(names()).toEqual(["hold-a"]);
  fireEvent.pointerLeave(list);
  flush();
  expect(names()).toEqual(["hold-b", "hold-a"]);
});

it("says nothing about a read result", () => {
  view([agent("quiet", done)]);
  expect(row("quiet").textContent).toBe("quiet");
});

it("offers a terminal at the refused Claude folder without retrying or trusting it", async () => {
  const cwd = "/work/Harbor (one)/a very long branch";
  const open = vi.fn();
  const message = "Claude did not start. Review workspace trust.";
  view(
    [
      agent("Rate check", {
        kind: "claude",
        cwd,
        phase: "failed",
        error: { code: "trust_required", message },
        lastResult: { ...result, status: "failed", preview: message },
      }),
    ],
    [],
    {},
    1,
    undefined,
    { onOpenFolder: open },
  );
  expect(row("Rate check").textContent).toContain("Review folder trust");
  await click(row("Rate check"));
  const details = within(sessions());
  expect(details.getByText("claude")).toBeTruthy();
  const action = details.getByRole("button", { name: "Open terminal here" });
  expect(action.title).toBe(cwd);
  expect(open).not.toHaveBeenCalled();
  await click(action);
  expect(open).toHaveBeenCalledExactlyOnceWith(cwd);
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
});

it("offers the same trust recovery from keyboard attention without attempting a failed terminal", async () => {
  const open = vi.fn();
  both(
    [
      agent("Trust", {
        kind: "claude",
        phase: "failed",
        error: { code: "trust_required", message: "Review the folder" },
      }),
    ],
    [],
    {},
    1,
    undefined,
    { onOpenFolder: open },
  );
  const line = document.querySelector<HTMLElement>('[data-line="Trust"]');
  if (!line) throw new Error("Missing trust request");
  line.focus();
  fireEvent.keyDown(line, { key: "Enter" });
  await settle();
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
  await press("Open terminal here");
  expect(open).toHaveBeenCalledExactlyOnceWith("/work/app");
});

it("formats inline code and emphasis without loading content or acting on markup", async () => {
  const raw = "`rate(10)` returns **8**. <img src=x>";
  view([agent("Retry", { ...done, lastResult: { ...result, preview: raw } })]);
  await act("Retry", "Show answer");
  await vi.dynamicImportSettled();
  await settle();
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
  const detail = sessions().querySelector(".agent-result");
  if (!detail) throw new Error("Missing answer");
  expect(detail.querySelector("code")?.textContent).toBe("rate(10)");
  expect(detail.querySelector("strong")?.textContent).toBe("8");
  expect(detail.textContent).toBe("rate(10) returns 8. <img src=x>");
  expect(detail.querySelector("img")).toBeNull();
  await click(row("Retry"));
  expect(native.orchOpenTerminal).toHaveBeenCalledExactlyOnceWith("Retry");
});

it("shows a report with its headings, lists and code, not their markup", async () => {
  const raw =
    "# Study\n\n- one\n- **two**\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n```\n**literal**\n```";
  view([agent("Report", { ...done, lastResult: { ...result, preview: raw } })]);
  await act("Report", "Show answer");
  await vi.dynamicImportSettled();
  await settle();
  const detail = sessions().querySelector(".agent-result");
  expect(detail?.querySelector("h1")?.textContent).toBe("Study");
  expect(detail?.querySelectorAll("li")).toHaveLength(2);
  expect(detail?.querySelectorAll("td")).toHaveLength(2);
  expect(detail?.querySelector("pre")?.textContent).toContain("**literal**");
  expect(detail?.textContent).not.toMatch(/# Study|\*\*two/);
});

it("keeps a refused Claude launch visible after the lead receives the failure", () => {
  const ui = view([
    agent("Lead"),
    agent("Blocked reader", {
      kind: "claude",
      parent: "Lead",
      phase: "failed",
      error: { code: "trust_required", message: "Review folder trust" },
    }),
  ]);
  ui.set("attention", attentionOf([], [], {}));
  expect(names()).toEqual(["Lead", "Blocked reader"]);
});

it("opens the session on a click and marks it read", async () => {
  view([agent("read", unread)]);
  expect(row("read").textContent).toContain("Done");
  await click(row("read"));
  expect(native.attentionSeen).toHaveBeenCalledWith("read", 2);
  expect(native.orchOpenTerminal).toHaveBeenCalledExactlyOnceWith("read");
  expect(sessions().querySelector(".agent-result")).toBeNull();
});

it("shows and hides the answer with its own button", async () => {
  view([agent("read", unread)]);
  await act("read", "Show answer");
  expect(native.attentionSeen).toHaveBeenCalledWith("read", 2);
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
  expect(await screen.findByText("All checks passed")).toBeDefined();
  await act("read", "Hide answer");
  expect(sessions().querySelector(".agent-result")).toBeNull();
});

it("opens the live turn without displaying the previous answer", async () => {
  const ui = view([agent("Follow-up", done)]);
  await act("Follow-up", "Show answer");
  expect(sessions().querySelector(".agent-result")?.textContent).toBe(
    result.preview,
  );
  ui.update([
    agent("Follow-up", { lastResult: { ...result, truncated: true } }),
  ]);
  await settle();
  expect(native.orchRead).not.toHaveBeenCalled();
  await click(row("Follow-up"));
  expect(native.orchOpenTerminal).toHaveBeenCalledWith("Follow-up");
  expect(sessions().querySelector(".agent-result")).toBeNull();
});

it("preserves glob paths and arithmetic in a worker answer", async () => {
  const raw = "Search **/src and **/lib with grep. Compute 2 ** 3 ** 4.";
  view([agent("Paths", { ...done, lastResult: { ...result, preview: raw } })]);
  await act("Paths", "Show answer");
  expect(sessions().querySelector(".agent-result")?.textContent).toBe(raw);
});

it("focuses a matching child instead of opening the unrelated lead from search", async () => {
  view([agent("Review"), agent("Resubmit", { parent: "Review", ...done })]);
  await press("Search sessions");
  const field = screen.getByRole("searchbox");
  fireEvent.input(field, { target: { value: "resubmit" } });
  await settle();
  fireEvent.keyDown(field, { key: "Enter" });
  await settle();
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(row("Resubmit"));
});

it("asks for the terminal of a headless agent and takes a refusal calmly", async () => {
  view([agent("head")]);
  await click(row("head"));
  expect(native.orchOpenTerminal).toHaveBeenCalledWith("head");
  expect(
    screen.getByText("Its terminal cannot be opened here yet."),
  ).toBeDefined();
  expect(screen.queryByRole("alert")?.textContent ?? "").toBe("");
});

it("loads the full text of a shortened result", async () => {
  native.orchRead.mockResolvedValue({ text: "The whole story", result });
  view([
    agent("long", { ...unread, lastResult: { ...result, truncated: true } }),
  ]);
  await act("long", "Show answer");
  expect(native.orchRead).toHaveBeenCalledWith("long", 1);
  expect(await screen.findByText("The whole story")).toBeDefined();
});

it("renders an OSC title as text and focuses by tab and leaf", async () => {
  const title = "<img src=x> $(echo 42)";
  const { onActivate } = view([], [], {
    4: {
      tabId: 2,
      leafId: 3,
      title,
      session: {
        agent: "claude",
        state: "working",
        cwd: "/work/site",
        stateSince: 1,
        pendingPermissions: [],
        subagents: {},
      },
    },
  });
  expect(screen.getByText(title).childElementCount).toBe(0);
  const name = button(/^<img src=x> \$\(echo 42\), Claude, working/);
  await click(name);
  expect(onActivate.mock.calls).toEqual([[2, 3]]);
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
});

it("focuses the terminal of a terminal agent and of its sub-agent", async () => {
  const subagents = {
    s: { id: "s", type: "Explore", state: "running", startedAt: 1 },
  };
  const { onActivate } = view([], [], shell(undefined, { subagents }));
  await click(row("Claude session"));
  await click(row("Explore"));
  expect(onActivate.mock.calls).toEqual([
    [2, 3],
    [2, 3],
  ]);
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
});

it("folds finished workers into one line at the end of their lead", () => {
  view([
    agent("boss"),
    agent("one", { parent: "boss", ...unread }),
    agent("two", { parent: "boss", phase: "stopped" }),
    agent("three", { parent: "boss" }),
  ]);
  expect(names()).toEqual(["boss", "three", "2 finished"]);
  expect(button("2 finished").getAttribute("aria-expanded")).toBe("false");
  const fold = button("2 finished");
  fold.focus();
  fireEvent.keyDown(fold, { key: "ArrowRight" });
  flush();
  expect(names()).toEqual(["boss", "three", "2 finished", "one", "two"]);
  // One line from the lead: they are its workers like any other.
  expect(row("one").closest("ul")).toBe(row("three").closest("ul"));
  fireEvent.keyDown(fold, { key: "ArrowLeft" });
  flush();
  expect(names()).toEqual(["boss", "three", "2 finished"]);
  expect(document.activeElement).toBe(fold);
  expect(native.attentionSeen).not.toHaveBeenCalled();
});

it("shows how a worker asks, and what an idle lead has not received", () => {
  const access = { fs: "workspaceWrite", network: false, approvals: "auto" };
  const lead = { phase: "idle", queuedMessages: 1, access } as const;
  const worker = agent("helper", { parent: "chief", access } as never);
  const { set } = view([agent("chief", lead as never), worker]);
  expect(row("helper").title).toContain("Works without asking you");
  expect(row("chief").title).not.toContain("asking");
  expect(screen.getByText("1 message queued")).toBeTruthy();
  set(
    "orchestration:agents",
    Object.fromEntries(
      [agent("chief", { ...lead, phase: "working" } as never), worker].map(
        (item) => [item.id, item],
      ),
    ),
  );
  expect(screen.queryByText("1 message queued")).toBeNull();
});

it("keeps a failed worker out of the fold until its line is gone", () => {
  const { set } = view([
    agent("chief"),
    agent("broken", {
      parent: "chief",
      phase: "failed",
      error: { message: "No port" },
    }),
  ]);
  expect(names()).toEqual(["chief", "broken"]);
  expect(row("broken").textContent).toContain("No port");
  set("attention", attentionOf([], [], {}));
  expect(names()).toEqual(["chief", "1 failed"]);
});

it.each([
  ["Stop all", "stop"],
  ["Keep them running", "detach"],
])("asks before stopping a lead: %s", async (label, mode) => {
  const lead = `lead-${mode}`;
  view([agent(lead), agent("w", { parent: lead })]);
  await act(lead, "Stop");
  expect(native.orchStop).not.toHaveBeenCalled();
  expect(screen.getByText("Stop its agents too? 1 still open.")).toBeDefined();
  clock += 500;
  await press(label);
  expect(native.orchStop).toHaveBeenCalledWith(lead, mode);
  expect(screen.queryByText(/Stop its agents too/)).toBeNull();
});

it("stops a lone agent at once and says when that fails", async () => {
  native.orchStop.mockRejectedValue({ code: "internal" });
  view([agent("solo")]);
  await act("solo", "Stop");
  expect(native.orchStop).toHaveBeenCalledWith("solo", "stop");
  expect(screen.getByText("That did not work. Try again.")).toBeDefined();
});

it("opens one message field, sends, and says when it is queued", async () => {
  native.orchSend.mockResolvedValue({ message: "m", delivery: "queued" });
  view([agent("chat"), agent("other-chat")]);
  expect(screen.queryByRole("textbox")).toBeNull();
  await act("other-chat", "Message");
  await act("chat", "Message");
  const box = screen.getByRole("textbox", { name: "Message chat" });
  expect(document.activeElement).toBe(box);
  fireEvent.input(box, { target: { value: "Also run lint" } });
  flush();
  fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
  fireEvent.keyDown(box, { key: "Enter", keyCode: 229 });
  expect(native.orchSend).not.toHaveBeenCalled();
  fireEvent.keyDown(box, { key: "Enter" });
  await settle();
  expect(native.orchSend).toHaveBeenCalledWith("chat", "Also run lint", false);
  expect(screen.getByText(/^Queued/)).toBeDefined();
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(document.activeElement).toBe(row("chat"));
});

it("closes the message field with Escape and keeps the draft", async () => {
  view([agent("draft")]);
  await act("draft", "Message");
  const box = screen.getByRole("textbox");
  fireEvent.input(box, { target: { value: "Half a th" } });
  flush();
  fireEvent.keyDown(box, { key: "Escape" });
  await settle();
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(document.activeElement).toBe(row("draft"));
  await act("draft", "Message");
  expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
    "Half a th",
  );
});

it("removes an ended agent and moves focus to its neighbour", async () => {
  const rest = agent("stay", { phase: "stopped" });
  const { update } = view([rest, agent("leave", { phase: "stopped" })]);
  row("leave").focus();
  await act("leave", "Remove");
  expect(native.orchRemove).toHaveBeenCalledWith("leave");
  update([rest]);
  await settle();
  expect(document.activeElement).toBe(row("stay"));
});

it("keeps an unverified worker out of finished counts while preserving its last reply", async () => {
  const lead = agent("Inspect rates");
  const prior = agent("Previous rate check", {
    kind: "claude",
    parent: lead.id,
    phase: "failed",
    lastResult: {
      ...result,
      status: "failed",
      preview: "Workspace not trusted. Open Claude in /private/long/path",
    },
  });
  const retry = agent("Rate check retry", {
    kind: "claude",
    parent: lead.id,
    ...done,
    ...lost,
  });
  const fresh = agent("Fresh rate check", {
    kind: "claude",
    parent: lead.id,
    ...done,
  });
  const ui = view([lead, prior, retry, fresh]);
  ui.set("attention", attentionOf([], [], {}));
  // Finished before Terax lost it, so it is simply finished.
  expect(names()).toEqual([lead.id, "2 finished, 1 failed"]);
  await press("2 finished, 1 failed");
  expect(row(retry.id).textContent).toContain("Done");
  expect(row(prior.id).textContent).not.toContain("/private/");
  expect(row(fresh.id).textContent).toContain("Done");
  await click(row(prior.id));
  expect(screen.getByText(/Workspace not trusted/)).toBeTruthy();
  expect(screen.queryByText("Open terminal here")).toBeNull();
  await click(row(retry.id));
  await vi.dynamicImportSettled();
  await settle();
  expect(screen.queryByText(/lost contact/)).toBeNull();
  expect(sessions().textContent).toContain(result.preview);
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
  expect(native.orchRemove).not.toHaveBeenCalled();
});

it("says that a worker cut off in its turn is disconnected", async () => {
  view([
    agent("Session"),
    agent("Interrupted", {
      parent: "Session",
      ...lost,
      lastResult: { ...result, status: "interrupted", preview: "Partial text" },
    }),
  ]);
  expect(row("Interrupted").textContent).toBe("InterruptedDisconnected");
  await click(row("Interrupted"));
  await vi.dynamicImportSettled();
  await settle();
  expect(sessions().textContent).toContain("Partial text");
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
});

it("shows a saved result on restart without treating it as the current turn", async () => {
  const recovered = agent("Restore", {
    ...lost,
    phase: "starting",
    lastResult: { ...result, at: Date.now() - 3_600_000 },
  });
  const ui = view([recovered]);
  await click(row("Restore"));
  expect(
    screen.getByText(
      "Terax lost contact while it was working. Its last answer, 1h ago:",
    ),
  ).toBeTruthy();
  expect(sessions().textContent).toContain(result.preview);
  const detail = sessions().querySelector<HTMLElement>(".agent-result");
  if (!detail) throw new Error("Missing last answer");
  detail.focus();
  ui.update([agent("Restore", { phase: "working", lastResult: result })]);
  expect(sessions().textContent).not.toContain(result.preview);
  expect(screen.queryByText(/lost contact/)).toBeNull();
  expect(document.activeElement).toBe(row("Restore"));
});

it("keeps earlier attention separate when a reconnected idle worker has no current answer", async () => {
  view([
    agent("Original"),
    agent("Reconnected", {
      parent: "Original",
      phase: "idle",
      fresh: true,
      lastResult: null,
    }),
  ]);
  expect(row("Reconnected").textContent).not.toContain("Done");
  await click(row("Reconnected"));
  expect(native.orchOpenTerminal).toHaveBeenCalledWith("Reconnected");
  expect(native.attentionSeen).not.toHaveBeenCalled();
});

it("keeps the cut marker on an incomplete restored preview and ignores late replies", async () => {
  const saved = {
    ...result,
    at: Date.now(),
    truncated: true,
    preview: "Saved beginning",
  };
  const item = agent("Partial", {
    ...lost,
    phase: "starting",
    lastResult: saved,
  });
  let release!: (v: unknown) => void;
  native.orchRead
    .mockReturnValueOnce(
      new Promise((resolve) => {
        release = resolve;
      }),
    )
    .mockResolvedValueOnce({
      text: saved.preview,
      result: saved,
      truncated: true,
    });
  view([item]);
  await click(row("Partial"));
  await click(row("Partial"));
  await click(row("Partial"));
  expect(sessions().textContent).toContain("Saved beginning…");
  release({ text: "late reply", result: saved, truncated: false });
  await settle();
  expect(sessions().textContent).toContain("Saved beginning…");
  expect(sessions().textContent).not.toContain("late reply");
});

it("retries a disconnected worker without dropping its pending work", async () => {
  view([
    agent("lead"),
    agent("waiting", {
      ...lost,
      parent: "lead",
      native: { kind: "codex", threadId: "id" },
      queuedMessages: 1,
    }),
  ]);
  let reject!: (error: unknown) => void;
  native.orchOpenTerminal.mockReturnValueOnce(
    new Promise((_, fail) => {
      reject = fail;
    }),
  );
  expect(row("waiting").textContent).toContain("Disconnected");
  expect(screen.getByText("1 message queued")).toBeTruthy();
  await act("waiting", "Retry and open terminal");
  expect(screen.getByText("Checking worker access…")).toBeTruthy();
  await click(row("waiting"));
  expect(native.orchOpenTerminal).toHaveBeenCalledExactlyOnceWith("waiting");
  reject({ code: "access_exceeds_lead" });
  await settle();
  expect(screen.getByText(/could not verify/i)).toBeTruthy();
  native.orchOpenTerminal.mockResolvedValueOnce({ tabId: 7 });
  row("waiting").focus();
  fireEvent.click(row("waiting"), { detail: 0 });
  await settle();
  expect(native.orchOpenTerminal).toHaveBeenCalledTimes(2);
  expect(native.orchRemove).not.toHaveBeenCalled();
  expect(native.orchStop).not.toHaveBeenCalled();
});

it("keeps the recovery instruction available for an unverified launch", async () => {
  const message = "Check the session in Claude Code before retrying.";
  view([
    agent("blocked", {
      ...lost,
      phase: "starting",
      kind: "claude",
      error: { code: "agent_unavailable", message },
    }),
  ]);
  await click(row("blocked"));
  expect(screen.getByText(message)).toBeDefined();
  expect(screen.queryByText(/lost contact/)).toBeNull();
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
});

it("only looks at or removes an agent it lost contact with", async () => {
  view([agent("adrift", lost), agent("adrift-worker", { parent: "adrift" })]);
  await click(row("adrift"));
  expect(native.orchOpenTerminal).not.toHaveBeenCalled();
  expect(screen.getByText(/lost contact/)).toBeDefined();
  const head = row("adrift").parentElement as HTMLElement;
  expect(
    within(head)
      .getAllByRole("button")
      .slice(1)
      .map((item) => item.getAttribute("aria-label")),
  ).toEqual([
    "Review changes",
    "Remove from this list. It may still be running.",
  ]);
  await act("adrift", /^Remove.*may still be running/);
  expect(native.orchRemove).toHaveBeenCalledWith("adrift");
  expect(native.orchStop).not.toHaveBeenCalled();
});

it("clears ended agents but not a failure nobody looked at", async () => {
  view([
    agent("spent", { phase: "stopped" }),
    agent("unseen", { phase: "failed", error: { message: "No port" } }),
  ]);
  await press("Clear ended");
  expect(native.orchRemove.mock.calls).toEqual([["spent"]]);
});

it("moves through rows with the keyboard", () => {
  view([agent("k1"), agent("k2"), agent("k3")]);
  row("k3").focus();
  fireEvent.keyDown(row("k3"), { key: "ArrowDown" });
  expect(document.activeElement).toBe(row("k2"));
  fireEvent.keyDown(row("k2"), { key: "End" });
  expect(document.activeElement).toBe(row("k1"));
  fireEvent.keyDown(row("k1"), { key: "Home" });
  expect(document.activeElement).toBe(row("k3"));
});

it("stops its timer when it closes", () => {
  const set = vi.spyOn(globalThis, "setInterval");
  const clear = vi.spyOn(globalThis, "clearInterval");
  view([agent("tick")]);
  cleanup();
  expect(set.mock.calls.filter(([, ms]) => ms === 10_000)).toHaveLength(1);
  const stopped = clear.mock.calls.map(([timer]) => timer);
  for (const { value } of set.mock.results) expect(stopped).toContain(value);
});

const project = (name: string, patch: Fields = {}) => ({
  root: `/work/${name}`,
  name,
  icon: null,
  open: false,
  lastActiveAt: 1,
  more: 0,
  ...patch,
});
describe("sessions from outside", () => {
  // One moment for all: rows of the same age keep their order.
  const hoursAgo = Date.now() - 7_200_000;
  const session = (id: string, patch: Fields = {}) => ({
    key: `claude:${id}`,
    provider: "claude",
    sessionId: id,
    name: id,
    projectRoot: "/work/app",
    possibleDuplicate: false,
    cwd: "/work/app",
    branch: "main",
    worktree: null,
    place: "unknown",
    presence: "saved",
    since: null,
    startedAt: 1,
    lastActiveAt: hoursAgo,
    parent: null,
    action: "resume",
    ...patch,
  });
  const found = (sessions: Fields[], rest: Fields = {}) => ({
    projectRoot: "/work/app",
    projects: [project("app", { more: rest.more ?? 0 })],
    panes: [],
    agentProjects: {},
    scanning: false,
    sessions,
    more: 0,
    ...rest,
  });
  const recently = Date.now() - 60_000;
  const inApp = { presence: "idle", place: "claudeApp", action: "reveal" };

  it("does not call an own session ended that goes on somewhere else", () => {
    const native = { kind: "claude", sessionId: "s-1", shortId: null };
    const own = { kind: "claude", native, phase: "stopped" };
    const now = { ...inApp, name: "Login", presence: "working" };
    view([agent("Lead", own)], [], {}, 1, found([session("s-1", now)]));
    expect(names()).toEqual(["Login"]);
    expect(row("Login").getAttribute("aria-label")).toContain("working");
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
  });

  it("says where an open one runs and opens it once per click", async () => {
    view(
      [],
      [],
      {},
      1,
      found([session("Fix tides", { ...inApp, lastActiveAt: recently })]),
    );
    expect(row("Fix tides").textContent).toBe("Fix tidesmainClaude app1m");
    let finish = (_: null) => {};
    native.agentSessionOpen.mockReturnValue(
      new Promise((resolve) => (finish = resolve)),
    );
    fireEvent.click(row("Fix tides"));
    fireEvent.click(row("Fix tides"));
    finish(null);
    await settle();
    expect(native.agentSessionOpen.mock.calls).toEqual([["claude:Fix tides"]]);
  });

  it.each([
    ["folderGone", "This session’s folder no longer exists."],
    ["inUseElsewhere", "This session is in use elsewhere."],
    ["notVerified", "Terax could not verify that this session can be opened."],
  ])("explains why a session cannot open (%s)", async (unavailable, reason) => {
    view(
      [],
      [],
      {},
      1,
      found([session("x", { ...inApp, action: "none", unavailable })]),
    );
    await click(row("x"));
    expect(screen.getByText(reason)).toBeDefined();
    expect(native.agentSessionOpen).not.toHaveBeenCalled();
  });

  it("says calmly that a session is open twice, also while it works", () => {
    const twice = { ...inApp, presence: "working", liveProcessCount: 2 };
    const old = { ...inApp, liveProcessCount: 3 };
    view([], [], {}, 1, found([session("a", twice), session("b", old)]));
    expect(row("a").textContent).toContain("Open twicemainClaude app");
    expect(row("a").title).toContain("Write in only one of them");
    expect(row("b").textContent).toBe("bOpen 3 timesmainClaude app2h");
  });

  it("keeps sessions without a project folded below the projects", async () => {
    const chat = (id: string, patch: Fields = {}) =>
      session(id, { projectRoot: null, cwd: "/Users/mira", ...patch });
    const chats = [
      chat("Plan a trip"),
      chat("x", { name: null, startedAt: 1e12 }),
      chat("y", { name: null, startedAt: 2e12 }),
      chat("z", { name: null, ...inApp, lastActiveAt: recently }),
    ];
    const open = session("Fix tides", { ...inApp, lastActiveAt: recently });
    const { set } = view([], [], {}, 1, found([open, ...chats]));
    expect(names().at(-1)).toBe("No project");
    expect(names()).not.toContain("Plan a trip");
    await press("No project");
    expect(names().at(-1)).toBe("3 untitled");
    expect(document.body.textContent).not.toContain("Untitled ");
    await press("3 untitled");
    expect(screen.getAllByText(/^Started /)).toHaveLength(3);
    // One that works is never hidden behind the line.
    const busy = { ...chats[3], presence: "working" };
    set("agents:found", found([open, ...chats.slice(0, 3), busy]));
    expect(button("2 untitled")).toBeDefined();
    expect(row("New session")).toBeDefined();
    await press("No project");
  });

  it("only identifies the requested model on an unverified launch", () => {
    view([agent("unconfirmed", { ...lost, model: "haiku", effort: "low" })]);
    expect(row("unconfirmed").title).toContain("Requested haiku Low");
    expect(row("unconfirmed").textContent).not.toContain("haiku");
  });

  it("can request even a single older session and hides the control once it arrives", async () => {
    const { set } = view([], [], {}, 1, found([], { more: 1 }));
    await press("Show more");
    expect(native.agentSessionsMoreFor).toHaveBeenCalledWith("/work/app");
    expect(screen.queryByText("Show less")).toBeNull();
    set("agents:found", found([session("Older task")]));
    await settle();
    expect(row("Older task")).toBeDefined();
    expect(screen.queryByText("Show less")).toBeNull();
  });

  it("shows six recent ones, then all, and asks for older ones", async () => {
    const all = Array.from({ length: 9 }, (_, i) =>
      session(`s${i}`, { lastActiveAt: Date.now() - i * 1000 }),
    );
    const { set } = view([], [], {}, 1, found(all, { more: 4 }));
    const shown = () => names().filter((name) => name?.startsWith("s"));
    expect(shown()).toEqual(["s0", "s1", "s2", "s3", "s4", "s5"]);
    expect(names().at(-1)).toBe("Show more");
    await press("Show more");
    expect(shown()).toHaveLength(9);
    expect(native.agentSessionsMoreFor).toHaveBeenCalledWith("/work/app");
    expect(button("Show more")).toBeDefined();
    set(
      "agents:found",
      found([...all, ...[9, 10, 11, 12].map((i) => session(`s${i}`))]),
    );
    await settle();
    expect(shown()).toHaveLength(13);
    expect(names().at(-1)).toBe("Show less");
  });

  it("can search a project with only older sessions and distinguishes a failed search", async () => {
    view([], [], {}, 1, found([], { more: 3 }));
    expect(screen.queryByText("No agents yet")).toBeNull();
    await press("Search sessions");
    const field = screen.getByRole("searchbox");
    native.agentSessionsSearch.mockRejectedValueOnce(new Error("unavailable"));
    fireEvent.input(field, { target: { value: "tide" } });
    await settle();
    expect(screen.getByText("Session search is unavailable.")).toBeDefined();
    native.agentSessionsSearch.mockResolvedValueOnce({
      sessions: [session("Tides")],
      total: 1,
    });
    fireEvent.input(field, { target: { value: "tides" } });
    await settle();
    expect(row("Tides")).toBeDefined();
    expect(native.agentSessionsMoreFor).not.toHaveBeenCalled();
  });

  it("keeps a resumed session in place until the pointer leaves", () => {
    const { set } = view([], [], {}, 1, found([session("a"), session("b")]));
    fireEvent.pointerEnter(sessions());
    flush();
    const before = names();
    set("agents", shell(undefined, { sessionId: "a", cwd: "/work/app" }));
    set("agents:found", found([session("b")]));
    expect(names()).toEqual(before);
    fireEvent.pointerLeave(sessions());
    flush();
    expect(names()).toEqual(["New session", "b"]);
  });

  it("tells the engine when the view opens and closes", () => {
    view([]);
    cleanup();
    expect(native.agentSessionsWatch.mock.calls).toEqual([[true], [false]]);
  });

  it("has no heading or hint around the sessions, and says when it still looks", () => {
    const { set } = view([agent("solo")], [], {}, 1, found([session("Older")]));
    expect(sessions().textContent).not.toMatch(/recent|resume|session/i);
    expect(names()).toEqual(["solo", "Older"]);
    expect(within(sessions()).queryAllByRole("heading")).toEqual([]);
    set("orchestration:agents", {});
    set("agents:found", found([], { scanning: true }));
    expect(
      screen.getByRole("status", { name: "Looking for sessions" }),
    ).toBeDefined();
    set("agents:found", found([]));
    expect(screen.getByText("No agents yet")).toBeDefined();
  });

  it("tells a worktree from a branch by its icon and in words", () => {
    view(
      [],
      [],
      {},
      1,
      found([
        session("Here", { ...inApp, branch: "main" }),
        session("There", { ...inApp, branch: "fix/tides", worktree: "tides" }),
      ]),
    );
    const icon = (name: string) =>
      row(name).querySelector(".agent-branch svg")?.innerHTML;
    expect(icon("Here")).toBeTruthy();
    expect(icon("There")).toBeTruthy();
    expect(icon("There")).not.toBe(icon("Here"));
    expect(row("There").getAttribute("aria-label")).toContain(
      "fix/tides, in a worktree",
    );
    expect(row("Here").getAttribute("aria-label")).not.toContain("worktree");
  });

  it("states each uncertain-row tooltip fact once", () => {
    view(
      [],
      [],
      {},
      1,
      found([
        session("Fixture", {
          possibleDuplicate: true,
          presence: "working",
          place: "terminal",
          action: "none",
          unavailable: "notVerified",
        }),
      ]),
    );
    const lines = row("Fixture").title.split("\n");
    expect(lines).toHaveLength(4);
    expect(lines[0]).toBe("Fixture");
    expect(lines[1]).toMatch(/^Terminal, working/);
    expect(lines[2]).toBe("/work/app");
    expect(lines[3]).toBe(
      "Terax could not verify that this session can be opened.",
    );
  });

  it("keeps a recent one to a line and puts its branch in the label", () => {
    view([], [], {}, 1, found([session("y", { branch: "fix/tides" })]));
    expect(row("y").textContent).toBe("y2h");
    expect(row("y").getAttribute("aria-label")).toContain("fix/tides");
    expect(row("y").title).toContain("fix/tides");
  });

  describe("in several projects", () => {
    const at = (name: string, patch: Fields = {}) => ({
      projectRoot: `/work/${name}`,
      cwd: `/work/${name}`,
      ...patch,
    });
    const working = { presence: "working", place: "claudeApp" };
    const several = (rest: Fields = {}) =>
      found(
        [
          session("sail", at("app", { ...working })),
          session("moor", at("site", { ...working, presence: "waiting" })),
          session("idle", at("site", { ...inApp })),
          session("kept", at("old")),
          session("gone", at("older")),
        ],
        {
          projects: [
            project("app"),
            project("site"),
            project("old", { lastActiveAt: 9 }),
            project("older"),
          ],
          ...rest,
        },
      );
    const header = (name: string | RegExp) =>
      document.querySelector(
        `[data-fold][title="/work/${name}"]`,
      ) as HTMLElement;
    const stored = new Map<string, string>();
    beforeEach(() => {
      stored.clear();
      vi.stubGlobal("localStorage", {
        getItem: (key: string) => stored.get(key) ?? null,
        setItem: (key: string, value: string) => stored.set(key, value),
      });
    });
    afterEach(async () => {
      vi.unstubAllGlobals();
      const all = screen.queryByRole("button", { name: "Show all projects" });
      if (all) await click(all);
    });

    it("keeps the active workspace together above the other projects and handles a tab switch", async () => {
      const tabs = ["app", "site"].map((name, i) => ({
        id: i + 1,
        kind: "terminal",
        activeLeafId: i + 1,
        cwd: `/work/${name}`,
      }));
      const { show } = view([], [], {}, 1, several(), { tabs });
      const current = () =>
        sessions().querySelector("[data-current] > .agent-project button");
      expect(current()).toBe(header("app"));
      expect(header("site").getAttribute("aria-expanded")).toBe("false");
      expect(header("site").textContent).toBe("siteWaiting");
      expect(row("sail").closest("[data-current]")).toBeTruthy();
      show(2);
      expect(current()).toBe(header("site"));
      expect(row("moor").closest("[data-current]")).toBeTruthy();
      expect(header("app").getAttribute("aria-expanded")).toBe("false");
      await click(header("app"));
      expect(row("sail").closest("[data-current]")).toBeNull();
      await click(header("app"));
    });

    it("follows the focused split, file and Git checkout without guessing a private tab's project", () => {
      const tabs = [
        {
          id: 1,
          kind: "terminal",
          cwd: "/work/app",
          activeLeafId: 3,
          tree: {
            kind: "split",
            children: [
              { kind: "leaf", id: 2, cwd: "/work/app" },
              { kind: "leaf", id: 3, cwd: "/work/site/src" },
            ],
          },
        },
        { id: 2, kind: "editor", path: "/work/old/src/header.ts" },
        { id: 3, kind: "git-diff", repoRoot: "/work/app", path: "src/lib.rs" },
        { id: 4, kind: "terminal", private: true, cwd: "/work/site" },
      ];
      const { show } = view([], [], {}, 1, several(), { tabs });
      const active = () =>
        sessions().querySelector("[data-current] > .agent-project button");
      expect(active()).toBe(header("site"));
      show(2);
      expect(active()).toBe(header("old"));
      expect(row("kept")).toBeTruthy();
      show(3);
      expect(active()).toBe(header("app"));
      show(4);
      expect(active()).toBeNull();
    });

    it("opens one project without a focused workspace and marks the one where something waits", async () => {
      view([], [], {}, 1, several());
      expect(names()).toEqual(["app", "sail", "siteWaiting", "Other projects"]);
      await press(/^Other projects/);
      expect(names().slice(-2)).toEqual([
        expect.stringMatching(/^old/),
        expect.stringMatching(/^older/),
      ]);
      await click(header("old"));
      expect(row("kept")).toBeDefined();
      await press(/^Other projects/);
    });

    it("keeps an older open project distinct from history and follows last use after the pointer leaves", () => {
      const tasks = [
        session("First", at("first", { ...inApp })),
        session("Second", at("second", { ...inApp })),
        session("History", at("old")),
      ];
      const data = (first: number) =>
        found(tasks, {
          projects: [
            project("first", { lastActiveAt: first }),
            project("second", { lastActiveAt: 2 }),
            project("old", { lastActiveAt: 9 }),
          ],
        });
      const { set } = view([], [], {}, 1, data(1));
      expect(names().slice(0, 2)).toEqual(["second", "Second"]);
      expect(row("Second").textContent).toContain("Claude app");
      expect(names().at(-1)).toBe("Other projects");
      fireEvent.pointerEnter(sessions());
      flush();
      set("agents:found", data(3));
      expect(names().slice(0, 2)).toEqual(["second", "Second"]);
      fireEvent.pointerLeave(sessions());
      flush();
      expect(names().slice(0, 2)).toEqual(["first", "First"]);
    });

    it("puts the idle Codex terminal above a desktop project and 50 unrelated sessions", async () => {
      const cwd = "/Users/mira/.codex";
      const terminal = shell(undefined, { cwd, agent: "codex", state: "idle" });
      const sessions = [
        session("Desktop", {
          ...inApp,
          key: "codex:Desktop",
          provider: "codex",
          place: "codexApp",
          lastActiveAt: recently,
        }),
        session("Kept", at("archive")),
        ...Array.from({ length: 50 }, (_, i) =>
          session(`Past ${i}`, { cwd: "/Users/mira", projectRoot: null }),
        ),
      ];
      const panes = [{ ptyId: 9, tabId: 2, leafId: 3, projectRoot: null }];
      const tabs = [{ id: 2, kind: "terminal", activeLeafId: 3, cwd }];
      view([], [], terminal, 2, found(sessions, { panes }), { tabs });
      expect(names()).toEqual([
        "Codex session",
        "app",
        "Other projects",
        expect.stringMatching(/^No project/),
      ]);
      const current = row("Codex session");
      expect(current.getAttribute("aria-current")).toBe("true");
      expect(current.textContent).toContain(".codex");
      expect(header("app").getAttribute("aria-expanded")).toBe("false");
      const without = button(/^No project/);
      fireEvent.keyDown(without, { key: "ArrowRight" });
      flush();
      expect(names().filter((name) => name === "Codex session")).toHaveLength(
        1,
      );
      expect(names()).toContain("Past 0");
      fireEvent.keyDown(without, { key: "ArrowLeft" });
      flush();
      expect(names()).not.toContain("Past 0");
    });

    it("keeps unrelated history folded when the active home session has no other projects", () => {
      const cwd = "/home/mira";
      const panes = [{ ptyId: 9, tabId: 2, leafId: 3, projectRoot: null }];
      view(
        [],
        [],
        shell(undefined, { cwd }),
        2,
        found([session("Kept", { cwd, projectRoot: null })], { panes }),
      );
      expect(row("Claude session").textContent).toContain("Home folder");
      expect(names()).toEqual([
        "Claude session",
        expect.stringMatching(/^No project/),
      ]);
    });

    it("moves the active family to the front without detaching its worker or disturbing a held list", () => {
      const lead = agent("Lead", { projectRoot: "/work/site" });
      const worker = agent("Worker", {
        parent: "Lead",
        surface: { kind: "pane", ptyId: 7, tabId: 5, leafId: 9 },
      });
      const tabs = [
        { id: 2, kind: "terminal", activeLeafId: 3, cwd: "/work/app" },
        { id: 5, kind: "terminal", activeLeafId: 9, cwd: "/trees/patch" },
      ];
      const { show } = view(
        [lead, worker, agent("Newer", { projectRoot: "/work/site" })],
        [],
        shell(undefined, { cwd: "/work/app" }),
        2,
        several(),
        { tabs },
      );
      expect(names().slice(0, 2)).toEqual(["app", "Claude session"]);
      const before = names();
      fireEvent.pointerEnter(sessions());
      flush();
      show(5);
      expect(names()).toEqual(before);
      fireEvent.pointerLeave(sessions());
      flush();
      expect(names().slice(0, 4)).toEqual(["site", "Lead", "Worker", "Newer"]);
      expect(row("Worker").getAttribute("aria-current")).toBe("true");
      expect(row("Worker").closest(".agent-kids")).toBeTruthy();
      expect(header("app").getAttribute("aria-expanded")).toBe("false");
    });

    it("keeps a focused worker with a result visible in its family", () => {
      const owner = agent("Owner");
      const worker = agent("Patch", {
        ...done,
        parent: "Owner",
        surface: { kind: "pane", ptyId: 7, tabId: 5, leafId: 9 },
      });
      view([owner, worker], [], {}, 5, several());
      expect(row("Patch").getAttribute("aria-current")).toBe("true");
      expect(row("Patch").closest(".agent-kids")).toBeTruthy();
    });

    it("uses the discovered non-project location of a managed terminal too", () => {
      const cwd = "/Users/mira/.claude";
      const lead = agent("Shell task", {
        cwd,
        projectRoot: cwd,
        kind: "claude",
        surface: { kind: "pane", ptyId: 7, tabId: 5, leafId: 9 },
      });
      const panes = [{ ptyId: 7, tabId: 5, leafId: 9, projectRoot: null }];
      view([lead], [], {}, 5, several({ panes }));
      expect(row("Shell task").textContent).toContain(".claude");
      expect(names()[0]).toBe("Shell task");
    });

    it("keeps the active terminal's location visible while a tool runs", () => {
      const cwd = "/Users/mira/.codex";
      const panes = [{ ptyId: 9, tabId: 2, leafId: 3, projectRoot: null }];
      const terminal = shell(undefined, {
        cwd,
        agent: "codex",
        currentTool: { name: "Read", inputPreview: "notes.txt" },
      });
      const tabs = [
        {
          id: 2,
          kind: "terminal",
          activeLeafId: 3,
          cwd,
          customTitle: "Check notes",
        },
      ];
      view([], [], terminal, 2, found([], { panes }), { tabs });
      expect(row("Check notes").textContent).toContain(".codex");
      expect(row("Check notes").title).toContain("Reading notes.txt");
    });

    it("does not grant icon access for hidden history or misidentify an unfocused split", async () => {
      const tabs = [
        { id: 2, kind: "terminal", activeLeafId: 4, cwd: "/work/app" },
      ];
      const data = several({
        projects: [
          project("app"),
          project("site"),
          project("old", { icon: "/work/old/logo.png" }),
        ],
      });
      native.workspaceProjectIcon.mockRejectedValue(new Error("not available"));
      view([], [], shell(), 2, data, { tabs });
      expect(header("app").getAttribute("aria-current")).toBe("true");
      expect(native.workspaceProjectIcon).not.toHaveBeenCalled();
      await press(/^Other projects/);
      expect(native.workspaceProjectIcon).toHaveBeenCalledExactlyOnceWith(
        "/work/old",
      );
      await press(/^Other projects/);
    });

    it("says what happens in a folded project and remembers the fold", async () => {
      view([], [], {}, 1, several(), {
        tabs: [{ id: 1, kind: "terminal", cwd: "/work/site" }],
      });
      await click(header("site"));
      expect(header("site").textContent).toBe("siteWaiting");
      expect(names()).not.toContain("idle");
      expect(localStorage.getItem("terax.agents.folded")).toBe(
        '{"/work/site":true}',
      );
      await click(header("site"));
      expect(localStorage.getItem("terax.agents.folded")).toBe("{}");
    });

    it("opens the app where an outside session waits", async () => {
      view([], [], {}, 1, several());
      await click(header("site"));
      expect(row("moor").textContent).toContain("Waiting");
      await click(row("moor"));
      expect(native.agentSessionOpen).toHaveBeenCalledWith("claude:moor");
      await click(header("site"));
    });

    it("starts a session in the project it was asked in", async () => {
      const onLaunch = vi.fn();
      view([], [], {}, 1, several(), { onLaunch });
      await click(
        screen.getAllByRole("button", { name: "New session here" })[1],
      );
      expect(onLaunch).toHaveBeenCalledWith("/work/site");
    });

    it("matches the branch and project of a pane at home without searching prompt text", async () => {
      const terminal = shell("sensitive-input", { agent: "codex" });
      const panes = [
        {
          ptyId: 9,
          tabId: 2,
          leafId: 3,
          key: null,
          titleMatch: null,
          projectRoot: "/work/site",
          worktree: null,
          branch: "fix/Łódź",
        },
      ];
      view([], [], terminal, 2, several({ projectRoot: "/Users/dev", panes }));
      await press("Search sessions");
      const field = screen.getByRole("searchbox");
      fireEvent.input(field, { target: { value: "LODZ siTe" } });
      await settle();
      expect(names()).toContain("New session");
      fireEvent.input(field, { target: { value: "sensitive-input" } });
      await settle();
      expect(
        screen.getByText('Nothing found for "sensitive-input".'),
      ).toBeDefined();
    });

    it("finds sessions by title and project, also saved ones", async () => {
      view([], [], {}, 1, several());
      await press("Search sessions");
      const field = screen.getByRole("searchbox");
      const look = (value: string) => {
        fireEvent.input(field, { target: { value } });
        flush();
      };
      native.agentSessionsSearch.mockResolvedValueOnce({
        sessions: [session("kept", at("old"))],
        total: 1,
      });
      look("old kept");
      await settle();
      expect(native.agentSessionsSearch).toHaveBeenCalledWith("old kept");
      expect(names()).toEqual([expect.stringMatching(/^old/), "kept"]);
      look("nowhere");
      await settle();
      expect(screen.getByText('Nothing found for "nowhere".')).toBeDefined();
      fireEvent.keyDown(field, { key: "Escape" });
      flush();
      expect(names()).toContain("sail");
    });

    it("ignores stale replies, opens an off-page hit and cancels without paging", async () => {
      let finish = (_: Fields) => {};
      native.agentSessionsSearch.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      );
      native.agentSessionsSearch.mockResolvedValueOnce({
        sessions: [session("kite")],
        total: 51,
      });
      view([], [], {}, 1, several({ more: 7 }));
      fireEvent.keyDown(row("sail"), { key: "k" });
      flush();
      const field = screen.getByRole("searchbox");
      fireEvent.input(field, { target: { value: "ki" } });
      await settle();
      finish({ sessions: [session("kept")], total: 1 });
      await settle();
      expect(
        screen.getByText("Showing the newest 1 of 51 matches."),
      ).toBeDefined();
      expect(names()).toEqual(["app", "kite"]);
      await click(row("kite"));
      expect(native.agentSessionOpen).toHaveBeenCalledWith("claude:kite");
      native.agentSessionsSearch.mockImplementationOnce(
        () => new Promise(() => {}),
      );
      fireEvent.input(field, { target: { value: "kit" } });
      flush();
      fireEvent.keyDown(field, { key: "Escape" });
      flush();
      expect(native.agentSessionsSearch.mock.calls).toEqual([
        ["k"],
        ["ki"],
        ["kit"],
        [""],
      ]);
      expect(native.agentSessionsMore).not.toHaveBeenCalled();
      expect(native.agentSessionsMoreFor).not.toHaveBeenCalled();
    });

    it("searches across 600 keyed rows without waiting for pages and shows the newest 20 first", async () => {
      const projects = Array.from({ length: 10 }, (_, i) =>
        project(`repo${i}`),
      );
      const rows = Array.from({ length: 600 }, (_, i) =>
        session(
          `report${i}`,
          at(`repo${i % 10}`, { lastActiveAt: Date.now() - i * 1000 }),
        ),
      );
      const wire = found([], {
        sessions: undefined,
        projects,
        ...Object.fromEntries(rows.map((row) => [`row:${row.key}`, row])),
      });
      native.agentSessionsSearch.mockResolvedValue({
        sessions: rows.slice(0, 50),
        total: 600,
      });
      const { set } = view([], [], {}, 1, wire);
      await press("Search sessions");
      const field = screen.getByRole("searchbox");
      for (let i = 0; i < 20; i++) {
        fireEvent.input(field, {
          target: { value: "report".slice(0, 1 + (i % 6)) },
        });
        flush();
        await Promise.resolve();
        flush();
      }
      // A time-only patch must not start another search.
      set("agents:found", {
        ...wire,
        ...Object.fromEntries(
          rows
            .slice(0, 10)
            .map((r) => [
              `row:${r.key}`,
              { ...r, lastActiveAt: r.lastActiveAt + 1 },
            ]),
        ),
      });
      expect(native.agentSessionsSearch).toHaveBeenCalledTimes(20);
      expect(native.agentSessionsMoreFor).not.toHaveBeenCalled();
      expect(
        screen.getByText("Showing the newest 20 of 600 matches."),
      ).toBeDefined();
      const shown = () => names().filter((n) => n?.startsWith("report"));
      expect(shown().sort()).toEqual(
        rows
          .slice(0, 20)
          .map((r) => r.name)
          .sort(),
      );
      await press("Show more");
      await press("Show more");
      expect(shown().sort()).toEqual(
        rows
          .slice(0, 50)
          .map((r) => r.name)
          .sort(),
      );
      expect(native.agentSessionsSearch).toHaveBeenCalledTimes(20);
    });

    it("renders keyed rows and refreshes a live search only on index changes", async () => {
      const fixture = (key: string, searchRevision: number) =>
        several({
          sessions: undefined,
          [`row:claude:${key}`]: session(key, working),
          searchRevision,
        });
      const { set } = view([], [], {}, 1, fixture("first", 1));
      expect(names()).toContain("first");
      set("agents:found", fixture("second", 2));
      expect(names()).toContain("second");
      expect(names()).not.toContain("first");
      await press("Search sessions");
      fireEvent.input(screen.getByRole("searchbox"), {
        target: { value: "café" },
      });
      await settle();
      set("agents:found", fixture("second", 2));
      expect(native.agentSessionsSearch).toHaveBeenCalledOnce();
      set("agents:found", fixture("third", 3));
      await settle();
      expect(native.agentSessionsSearch.mock.calls).toEqual([
        ["café"],
        ["café"],
      ]);
    });

    it("shows one project, but never hides the session on screen", async () => {
      const here = shell(undefined, { cwd: "/work/app", sessionId: "t" });
      view([], [], here, 2, several());
      await press("All projects");
      await settle();
      fireEvent.input(await screen.findByRole("searchbox"), {
        target: { value: "old" },
      });
      flush();
      fireEvent.keyDown(screen.getByRole("searchbox"), { key: "Enter" });
      await settle();
      expect(names()).toEqual(["app", "New session", "kept"]);
      expect(
        within(sessions()).getByRole("heading", { name: "old" }),
      ).toBeDefined();
      await press("Search sessions");
      const field = screen.getByRole("searchbox");
      fireEvent.input(field, { target: { value: "nonmatching" } });
      await settle();
      expect(names()).toEqual([]);
      fireEvent.keyDown(field, { key: "Escape" });
      flush();
      expect(names()).toEqual(["app", "New session", "kept"]);
      await press("Show all projects");
      expect(header("site").textContent).toBe("siteWaiting");
    });

    it("unfolds the project of the session that comes on screen", async () => {
      const here = shell(undefined, { cwd: "/work/app", sessionId: "t" });
      const { show } = view([], [], here, 1, several(), {
        tabs: [{ id: 1, kind: "terminal", cwd: "/work/app" }],
      });
      await click(header("app"));
      expect(names()).not.toContain("New session");
      show(2);
      expect(row("New session").getAttribute("aria-current")).toBe("true");
    });

    it("marks the project when a plain shell is on screen", () => {
      const tabs = [{ id: 5, kind: "terminal", cwd: "/work/old/src" }];
      view([], [], {}, 5, several(), { tabs });
      expect(names()[0]).toBe("old");
      expect(header("old").getAttribute("aria-current")).toBe("true");
    });

    it("does not redraw when nothing changed", () => {
      const { set } = view([], [], {}, 1, several());
      const before = [...document.querySelectorAll(".agents li")];
      set("agents:found", several());
      expect([...document.querySelectorAll(".agents li")]).toEqual(before);
    });

    it("says so when it cannot tell which session is open", async () => {
      view(
        [],
        [],
        shell(),
        1,
        several({
          sessions: [
            session(
              "twin",
              at("app", {
                ...inApp,
                lastActiveAt: recently,
                possibleDuplicate: true,
              }),
            ),
          ],
        }),
      );
      expect(row("Claude session").title).toContain("cannot tell");
      await click(header("app"));
      expect(row("twin").textContent).toContain("may be open in a tab");
      await click(header("app"));
    });
  });
});

it("takes back consent for a headless Claude lead without stopping its process", async () => {
  const lead = agent("Background", {
    kind: "claude",
    native: { kind: "claude", sessionId: "s", shortId: null },
  });
  const shown = view([lead]);
  await press("Take back permission to work with agents");
  expect(native.backgroundRevoke).toHaveBeenCalledExactlyOnceWith("Background");
  expect(native.orchStop).not.toHaveBeenCalled();
  const stopped = { ...lead, phase: "stopped" };
  shown.update([stopped]);
  expect(
    screen.queryByRole("button", {
      name: "Take back permission to work with agents",
    }),
  ).toBeNull();
});

describe("after Terax was closed", () => {
  const claude = { kind: "claude", sessionId: "s-1", shortId: null };
  const lead = { kind: "claude", native: claude, phase: "stopped" };

  it("continues an ended session of the person in one press", async () => {
    const onOpenTab = vi.fn();
    native.orchContinue.mockResolvedValue(7);
    view([agent("Login", lead)], [], {}, 1, undefined, { onOpenTab });
    await act("Login", "Continue");
    await settle();
    expect(native.orchContinue).toHaveBeenCalledExactlyOnceWith("Login");
    expect(onOpenTab).toHaveBeenCalledWith(7);
    native.orchContinue.mockRejectedValue("Terax cannot find this session.");
    await click(row("Login"));
    await settle();
    expect(screen.getByText("Terax cannot find this session.")).toBeDefined();
  });

  it("does not offer to continue a worker, which would lose its limits", () => {
    view([
      agent("Lead"),
      agent("Worker", { ...lead, parent: "Lead" }),
      agent("Job", { ...lead, native: { ...claude, shortId: "s" } }),
    ]);
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
  });

  it("says why Terax cannot see an agent", async () => {
    const reason = "Terax cannot find Claude on this computer.";
    view([
      agent("Adrift", {
        ...lost,
        observed: { kind: "stale", since: 1, reason },
      }),
    ]);
    await click(row("Adrift"));
    expect(
      screen.getByText(`Terax lost contact with this agent. ${reason}`),
    ).toBeDefined();
  });
});

describe("hiding", () => {
  const saved = (id: string, patch: Fields = {}) => ({
    key: `claude:${id}`,
    provider: "claude",
    sessionId: id,
    name: id,
    cwd: "/work/app",
    projectRoot: "/work/app",
    presence: "saved",
    place: "unknown",
    action: "resume",
    startedAt: 1,
    lastActiveAt: 1,
    ...patch,
  });
  const found = (...sessions: Fields[]) => ({ sessions, projects: [] });
  const kept = () => native.settingsUpdate.mock.lastCall?.[0].hiddenSessions;

  it("puts a session behind one row and takes it back, by key", () => {
    view([], [], {}, 1, found(saved("plan"), saved("notes")));
    expect(names()).toEqual(["plan", "notes"]);
    row("plan").focus();
    fireEvent.keyDown(row("plan"), { key: "Backspace" });
    flush();
    expect(names()).toEqual(["notes", "Hidden"]);
    expect(document.activeElement).toBe(row("notes"));
    expect(kept()).toEqual({ "claude:plan": expect.any(Number) });
    fireEvent.click(button("Hidden"));
    flush();
    expect(names()).toEqual(["notes", "Hidden", "plan"]);
    fireEvent.keyDown(row("plan"), { key: "Delete" });
    flush();
    expect(names()).toEqual(["plan", "notes"]);
    expect(kept()).toEqual({});
    expect(native.orchStop).not.toHaveBeenCalled();
    expect(native.orchRemove).not.toHaveBeenCalled();
  });

  it("forgets that it was hidden as soon as it works again", () => {
    const { set } = view([], [], {}, 1, found(saved("plan"), saved("notes")));
    fireEvent.keyDown(row("plan"), { key: "Delete" });
    flush();
    expect(names().slice(0, 2)).toEqual(["notes", "Hidden"]);
    set("agents:found", found(saved("plan", { presence: "working" })));
    flush();
    expect(names()).toEqual(["plan"]);
    expect(kept()).toEqual({});
  });

  it("offers it only where it would last", () => {
    const own = { native: { kind: "codex", threadId: "t" } };
    view([
      agent("busy", own),
      agent("quiet", {
        phase: "idle",
        native: { kind: "codex", threadId: "q" },
      }),
      agent("kid", { parent: "quiet", ...done, ...own }),
      agent("unknown", done),
    ]);
    const can = (name: string) =>
      !!within(row(name).parentElement as HTMLElement).queryByRole("button", {
        name: "Hide",
      });
    expect(["busy", "quiet", "unknown"].map(can)).toEqual([false, true, false]);
    fireEvent.click(button("1 finished"));
    flush();
    expect(can("kid")).toBe(false);
  });
});

describe("finished workers of a lead that went on after a restart", () => {
  const thread = (id: string) => ({ kind: "codex", threadId: id });
  const lead = agent("L0", {
    kind: "claude",
    phase: "stopped",
    native: { kind: "claude", sessionId: "s", shortId: null },
  });
  const kids = ["one", "two", "three", "four"].map((id, at) =>
    agent(id, {
      parent: "L0",
      phase: at > 1 ? "stopped" : "idle",
      lastResult: result,
      native: thread(id),
      ...lost,
    }),
  );
  const [pty] = Object.values(shell(undefined, { sessionId: "s" }));
  const tab = { 9: { ...pty, title: "Lead" } };
  const list = () => document.querySelector(".agents > ul") as HTMLElement;
  const enter = () => {
    fireEvent.pointerEnter(list());
    fireEvent.pointerMove(list());
    flush();
  };
  const leave = () => {
    fireEvent.pointerLeave(list());
    flush();
  };
  const tap = (name: string) => {
    fireEvent.click(button(name));
    flush();
  };
  const all = ["one", "two", "three", "four"];
  const start = () => {
    const shown = view([lead, ...kids], [], tab, 2);
    shown.set("agents:found", {
      sessions: [],
      projects: [],
      panes: [{ ptyId: 9, tabId: 2, leafId: 3, key: "claude:s" }],
    });
    // What was open in another test stays open.
    if (names().length > 2) tap("4 finished");
    return { ...shown, first: names() };
  };

  it("open and close only by a click, wherever the pointer is", () => {
    const { first, set, show } = start();
    expect(first.slice(1)).toEqual(["4 finished"]);
    const rows = (...more: string[]) => [first[0], "4 finished", ...more];
    enter();
    expect(names()).toEqual(rows());
    tap("4 finished");
    expect(names()).toEqual(rows(...all));

    // The click opens the terminal of the first one.
    const surface = { kind: "pane", ptyId: 10, tabId: 7, leafId: 8 };
    const opened = { ...kids[0], observed: { kind: "live" }, surface };
    set("orchestration:agents", byId([lead, opened, ...kids.slice(1)]));
    show(7);
    expect(row("one").getAttribute("aria-current")).toBe("true");
    for (const move of [leave, enter, leave, enter]) {
      move();
      expect(names()).toEqual(rows(...all));
    }
    // Closed, the one on screen is left, and the pointer changes nothing.
    tap("4 finished");
    for (const move of [leave, enter, leave, enter]) {
      expect(names()).toEqual(rows("one"));
      move();
    }
    tap("4 finished");
    expect(names()).toEqual(rows(...all));
    tap("4 finished");
    show(2);
    expect(names()).toEqual(rows());
    leave();
    expect(names()).toEqual(rows());
  });

  it("are put away together or one by one, and shown again", () => {
    const { first } = start();
    enter();
    tap("4 finished");
    fireEvent.keyDown(row("two"), { key: "Backspace" });
    flush();
    expect(names().slice(0, 5)).toEqual([
      first[0],
      "3 finished",
      "one",
      "three",
      "four",
    ]);
    fireEvent.keyDown(button("3 finished"), { key: "Backspace" });
    flush();
    expect(names().slice(0, 2)).toEqual([first[0], "Hidden"]);
    expect(
      Object.keys(native.settingsUpdate.mock.lastCall?.[0].hiddenSessions),
    ).toHaveLength(4);
    if (names().length === 2) tap("Hidden");
    expect(names().slice(2).sort()).toEqual([...all].sort());
    fireEvent.keyDown(row("two"), { key: "Backspace" });
    flush();
    expect(names().slice(0, 3)).toEqual([first[0], "1 finished", "two"]);
    expect(native.orchRemove).not.toHaveBeenCalled();
    expect(native.orchStop).not.toHaveBeenCalled();
  });
});
