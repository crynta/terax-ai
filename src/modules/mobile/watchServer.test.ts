import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PhoneDecision } from "./lib/decisions";
import type { MobileTerminal } from "./lib/protocol";

const terminal = {
  revision: 1,
  text: "hello",
  scroll: null as "report" | "arrows" | null,
  blockMode: "plain" as "prompt" | "running" | "alt" | "plain",
  foreground: 1,
};
const theme = { key: "dark" };
const native = { invoke: vi.fn() };

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => native.invoke(...args),
}));
vi.mock("@/modules/terminal/lib/terminalSessionApi", () => ({
  getLeafBlockMode: () => terminal.blockMode,
  leafProgramScroll: () => terminal.scroll ?? null,
  leafRevision: () => terminal.revision,
  leafScreen: () => ({ text: terminal.text, cols: 80 }),
  leafStyledScreen: () => ({
    screen: {
      text: terminal.text,
      from: 0,
      lines: [[terminal.text.length, 0]],
      styles: [{ fg: 1, bg: 2, flags: 0 }],
    },
    cols: 80,
    foreground: terminal.foreground,
    background: 2,
  }),
}));

const { createWatchServer } = await import("./watchServer");

function listed(
  leaf: number,
  extra: Partial<MobileTerminal> = {},
): MobileTerminal {
  return {
    leaf,
    tab: leaf,
    spaceId: "s",
    space: "Space",
    cold: false,
    title: `t${leaf}`,
    active: false,
    agent: "Claude",
    agentKey: "claude",
    agentStatus: null,
    ...extra,
  };
}

let terminals: MobileTerminal[];
let decisions: PhoneDecision[];
const warmTab = vi.fn();
const seen = vi.fn();

function server(withDash = false) {
  return createWatchServer({
    list: () => ({ terminals, spaces: [], launchers: [] }),
    decisions: () => decisions,
    agentKey: (agent) => agent,
    warmTab,
    seen,
    themeKey: () => theme.key,
    dash: withDash
      ? {
          sessions: () => ({
            1: {
              agent: "claude",
              status: "waiting",
              startedAt: 10,
              lastActivityAt: 20,
              attentionSince: 30,
            },
          }),
          timeline: () => ({
            turns: new Map([[1, 15]]),
            waited: new Map([[1, 4]]),
            ended: [],
            seq: 0,
          }),
          labelAgent: (agent) => agent,
        }
      : undefined,
  });
}

type Reply = Record<string, { version: string } & Record<string, unknown>>;

async function first(params: Record<string, unknown>) {
  const watches = server();
  const reply = (await watches.watch({
    watcher: "w",
    leaf: 1,
    ...params,
  })) as Reply;
  return { watches, reply };
}

beforeEach(() => {
  vi.useFakeTimers();
  terminals = [listed(1)];
  decisions = [];
  terminal.revision = 1;
  terminal.text = "hello";
  terminal.scroll = null;
  terminal.blockMode = "plain";
  terminal.foreground = 1;
  theme.key = "dark";
  native.invoke.mockReset();
  warmTab.mockReset();
  seen.mockReset();
});
afterEach(() => vi.useRealTimers());

describe("watch", () => {
  it("reports the shown terminal and checked cards as seen, listed panes only", async () => {
    terminals = [listed(1), listed(2)];
    const watches = server();
    await watches.watch({ watcher: "w", leaf: 1, seen: [2, 77] });
    expect(seen).toHaveBeenCalledWith([2, 1]);
    seen.mockReset();
    await watches.watch({ watcher: "w", leaf: 77, seen: [78] });
    await watches.watch({ watcher: "w", leaf: null });
    expect(seen).not.toHaveBeenCalled();
  });

  it("tells the phone when the program scrolls itself, and when that changes", async () => {
    const { reply } = await first({ wait: 20000 });
    expect(reply.screen).not.toHaveProperty("scroll");
    terminal.scroll = "report";
    const { reply: full } = await first({
      wait: 20000,
      since: { screen: reply.screen.version },
    });
    expect(full.screen).toMatchObject({ text: "hello", scroll: "report" });
    expect(full.screen.version).not.toBe(reply.screen.version);
  });

  it("tells the phone when the terminal waits at a block prompt, and when that changes", async () => {
    const { reply } = await first({ wait: 20000 });
    expect(reply.screen).not.toHaveProperty("prompt");
    terminal.blockMode = "prompt";
    const { reply: full } = await first({
      wait: 20000,
      since: { screen: reply.screen.version },
    });
    expect(full.screen).toMatchObject({ text: "hello", prompt: true });
    expect(full.screen.version).not.toBe(reply.screen.version);
  });

  it("answers at once with everything the phone does not have", async () => {
    const { reply } = await first({ wait: 20000 });
    expect(Object.keys(reply).sort()).toEqual(["decisions", "list", "screen"]);
    expect(reply.screen).toMatchObject({
      text: "hello",
      cols: 80,
      from: 0,
      fg: 1,
      bg: 2,
    });
    expect(reply.screen.styles).toEqual([[1, 2, 0]]);
    expect(reply.decisions.items).toEqual([]);
  });

  it("waits for a real change and reads the screen only when the terminal changed", async () => {
    const { watches, reply: had } = await first({ wait: 0 });
    const since = {
      list: had.list.version,
      decisions: had.decisions.version,
      screen: had.screen.version,
    };
    let answered: Reply | null = null;
    void watches
      .watch({ watcher: "w", leaf: 1, since, wait: 20000 })
      .then((value) => {
        answered = value as Reply;
      });
    await vi.advanceTimersByTimeAsync(500);
    expect(answered).toBeNull();
    terminal.revision = 2; // output that leaves the text as it was
    await vi.advanceTimersByTimeAsync(500);
    expect(answered).toBeNull();
    terminal.revision = 3;
    terminal.text = "hello world";
    await vi.advanceTimersByTimeAsync(150);
    expect(answered).not.toBeNull();
    expect(Object.keys(answered ?? {})).toEqual(["screen"]);
    expect((answered as unknown as Reply).screen.text).toBe("hello world");
  });

  it("times out as unchanged, and a newer watch from the page replaces the older", async () => {
    const { watches, reply: had } = await first({ wait: 0 });
    const since = {
      list: had.list.version,
      decisions: had.decisions.version,
      screen: had.screen.version,
    };
    const older = watches.watch({ watcher: "w", leaf: 1, since, wait: 20000 });
    const newer = watches.watch({ watcher: "w", leaf: 1, since, wait: 1000 });
    await expect(older).resolves.toEqual({ unchanged: true });
    await vi.advanceTimersByTimeAsync(1100);
    await expect(newer).resolves.toEqual({ unchanged: true });
  });

  it("reports open permission requests of listed terminals only", async () => {
    const base = {
      leaf: 1,
      agent: "claude",
      tool: "Bash",
      preview: "ls",
      suggestions: [],
      at: 1,
    };
    decisions = [
      { ...base, id: "a" },
      { ...base, id: "b", leaf: 7 },
    ];
    const { reply } = await first({ wait: 0 });
    expect(
      (reply.decisions.items as { id: string }[]).map((d) => d.id),
    ).toEqual(["a"]);
  });

  it("says when a terminal is gone or still asleep", async () => {
    terminals = [listed(2, { cold: true })];
    const gone = await first({ wait: 0 });
    expect(gone.reply.screen).toEqual({ version: "gone", gone: true });
    const cold = await first({ leaf: 2, wait: 0 });
    expect(cold.reply.screen).toMatchObject({ starting: true });
    expect(warmTab).toHaveBeenCalledWith(2);
  });

  it("reads the chat at most once a second while the screen keeps changing", async () => {
    native.invoke.mockResolvedValue({
      available: true,
      unchanged: true,
      version: "v1",
    });
    const watches = server();
    const had = (await watches.watch({
      watcher: "w",
      leaf: 1,
      wait: 0,
    })) as Reply;
    let since = {
      list: had.list.version,
      decisions: had.decisions.version,
      screen: had.screen.version,
      chat: "v1",
    };
    for (let i = 0; i < 5; i += 1) {
      terminal.revision += 1;
      terminal.text = `text ${i}`;
      const reply = (await watches.watch({
        watcher: "w",
        leaf: 1,
        view: "chat",
        since,
        wait: 20000,
      })) as Reply;
      since = { ...since, screen: reply.screen.version };
    }
    expect(native.invoke).toHaveBeenCalledTimes(1);
    expect(native.invoke).toHaveBeenCalledWith("agent_chat", {
      pane: 1,
      since: "v1",
    });
    native.invoke.mockResolvedValue({
      available: true,
      version: "v2",
      items: [{ role: "user", text: "hi" }],
    });
    await vi.advanceTimersByTimeAsync(1000);
    const reply = (await watches.watch({
      watcher: "w",
      leaf: 1,
      view: "chat",
      since,
      wait: 20000,
    })) as Reply;
    expect(reply.chat).toMatchObject({
      version: "v2",
      items: [{ role: "user", text: "hi" }],
    });
  });

  it("sends the dashboard only when asked, with the menu screen and the transcript brief", async () => {
    terminals = [listed(1, { agentStatus: "waiting" })];
    native.invoke.mockResolvedValue({
      available: true,
      version: "b1",
      files: 3,
      activity: "Edit a.rs",
      last: "Which one?",
      subagents: 2,
      subagentNames: ["Explore", 7],
      backgroundAgents: 1,
      backgroundAgentNames: ["Fixer", 9],
      shells: 1,
      shellList: [
        { description: "Dev server", command: "pnpm dev" },
        { description: 3, command: "ls" },
        { command: 7 },
        null,
      ],
    });
    const plainReply = (await server(true).watch({
      watcher: "w",
      wait: 0,
    })) as Reply;
    expect(plainReply.dash).toBeUndefined();
    const watches = server(true);
    const had = (await watches.watch({
      watcher: "w",
      dash: true,
      wait: 0,
    })) as Reply;
    expect(had.dash.agents).toEqual([
      {
        leaf: 1,
        since: 30,
        turnStart: 15,
        waited: 4,
        files: null,
        activity: null,
        last: null,
        subagents: 0,
        subagentNames: [],
        shells: 0,
        shellList: [],
        prompt: "hello",
      },
    ]);
    expect(native.invoke).toHaveBeenCalledWith("agent_brief", {
      pane: 1,
      since: null,
    });
    const next = (await watches.watch({
      watcher: "w",
      dash: true,
      since: {
        list: had.list.version,
        decisions: had.decisions.version,
        dash: had.dash.version,
      },
      wait: 20000,
    })) as Reply;
    expect(next.dash.agents).toMatchObject([
      {
        files: 3,
        activity: "Edit a.rs",
        last: "Which one?",
        subagents: 3,
        subagentNames: ["Explore", "Fixer"],
        shells: 1,
        shellList: [
          { description: "Dev server", command: "pnpm dev" },
          { description: null, command: "ls" },
        ],
      },
    ]);
    expect(native.invoke).toHaveBeenCalledTimes(1);
  });

  it("does not read the screen of an agent whose request Terax holds", async () => {
    terminals = [listed(1, { agentStatus: "waiting" })];
    decisions = [
      {
        id: "r1",
        leaf: 1,
        agent: "claude",
        tool: "Bash",
        preview: "ls",
        suggestions: [],
        at: 0,
      },
    ];
    native.invoke.mockResolvedValue({ available: false });
    const reply = (await server(true).watch({
      watcher: "w",
      dash: true,
      wait: 0,
    })) as Reply;
    expect(reply.dash.agents).toMatchObject([{ leaf: 1, prompt: null }]);
  });

  it("delivers a chat read with a later watch when the screen answered first", async () => {
    native.invoke.mockResolvedValue({
      available: true,
      version: "v2",
      items: [{ role: "assistant", text: "working" }],
    });
    const watches = server();
    const had = (await watches.watch({
      watcher: "w",
      leaf: 1,
      wait: 0,
    })) as Reply;
    let since: Record<string, string> = {
      list: had.list.version,
      decisions: had.decisions.version,
      screen: had.screen.version,
      chat: "v1",
    };
    const chats: unknown[] = [];
    for (let i = 0; i < 4; i += 1) {
      terminal.revision += 1;
      terminal.text = `output ${i}`;
      const reply = (await watches.watch({
        watcher: "w",
        leaf: 1,
        view: "chat",
        since,
        wait: 20000,
      })) as Reply;
      expect(reply.screen).toBeDefined();
      if (reply.chat) {
        chats.push(reply.chat);
        since = { ...since, chat: reply.chat.version };
      }
      since = { ...since, screen: reply.screen.version };
      await vi.advanceTimersByTimeAsync(300);
    }
    expect(chats).toEqual([
      {
        available: true,
        version: "v2",
        items: [{ role: "assistant", text: "working" }],
      },
    ]);
    expect(native.invoke).toHaveBeenCalledTimes(1);
  });

  it("wakes a waiting watch when the theme changes the screen's colours", async () => {
    const { watches, reply: had } = await first({ wait: 0 });
    const since = {
      list: had.list.version,
      decisions: had.decisions.version,
      screen: had.screen.version,
    };
    let answered: Reply | null = null;
    void watches
      .watch({ watcher: "w", leaf: 1, since, wait: 20000 })
      .then((value) => {
        answered = value as Reply;
      });
    terminal.foreground = 9;
    await vi.advanceTimersByTimeAsync(500);
    expect(answered).toBeNull();
    theme.key = "light";
    await vi.advanceTimersByTimeAsync(150);
    expect((answered as unknown as Reply | null)?.screen).toMatchObject({
      fg: 9,
    });
  });

  it("asks for the whole brief again after a failed read", async () => {
    terminals = [listed(1, { agentStatus: "waiting" })];
    native.invoke
      .mockResolvedValueOnce({ available: true, version: "b1", files: 1 })
      .mockRejectedValueOnce(new Error("busy"))
      .mockResolvedValue({ available: true, unchanged: true, version: "b1" });
    const watches = server(true);
    for (let i = 0; i < 3; i += 1) {
      await watches.watch({ watcher: "w", dash: true, wait: 0 });
      await vi.advanceTimersByTimeAsync(15_001);
    }
    expect(native.invoke.mock.calls.map((call) => call[1])).toEqual([
      { pane: 1, since: null },
      { pane: 1, since: "b1" },
      { pane: 1, since: null },
    ]);
  });

  it("answers waiting phones and forgets their state when phone access stops", async () => {
    native.invoke.mockResolvedValue({
      available: true,
      unchanged: true,
      version: "v1",
    });
    const watches = server();
    const had = (await watches.watch({
      watcher: "w",
      leaf: 1,
      view: "chat",
      since: { chat: "v1" },
      wait: 0,
    })) as Reply;
    expect(native.invoke).toHaveBeenCalledTimes(1);
    const waiting = watches.watch({
      watcher: "w",
      leaf: 1,
      view: "chat",
      since: {
        list: had.list.version,
        decisions: had.decisions.version,
        screen: had.screen.version,
        chat: "v1",
      },
      wait: 20000,
    });
    watches.reset();
    await expect(waiting).resolves.toEqual({ unchanged: true });
    // The page's chat read time was forgotten, so a new page reads at once.
    await watches.watch({
      watcher: "w",
      leaf: 1,
      view: "chat",
      since: { chat: "v1" },
      wait: 0,
    });
    expect(native.invoke).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(5000);
    expect(native.invoke).toHaveBeenCalledTimes(2);
  });

  it("answers every waiting phone when Terax reloads", async () => {
    const watches = server();
    const had = (await watches.watch({
      watcher: "w",
      leaf: 1,
      wait: 0,
    })) as Reply;
    const since = {
      list: had.list.version,
      decisions: had.decisions.version,
      screen: had.screen.version,
    };
    const waiting = watches.watch({
      watcher: "w",
      leaf: 1,
      since,
      wait: 20000,
    });
    watches.dispose();
    await expect(waiting).resolves.toEqual({ unchanged: true });
    expect(() => watches.watch({ watcher: "w" })).toThrow();
  });
});
