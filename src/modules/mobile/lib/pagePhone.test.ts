import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Option = {
  label: string;
  detail: string;
  number: number | null;
  checked: boolean | null;
  typed: boolean;
};
type Menu = { options: Option[]; selected: number; numbered?: boolean };
type Outcome = boolean | { ok: boolean; code?: string | null };
type Lost = { text: string; keys: string[] };
type Typer = {
  input(value: string): void;
  press(key: string): Promise<boolean>;
  paste(value: string): Promise<boolean>;
  freeze(): void;
  idle(): boolean;
  failed(): boolean;
};
type Address = {
  key: string | null;
  leaf: number | null;
  view: string | null;
  telegram: string | null;
  fromTelegram: boolean;
};
type Helpers = {
  choices(text: string): Menu | null;
  answerKeys(found: Menu, index: number, agent?: string): string[];
  reflowLines(lines: string[]): { text: string; line: number }[];
  reflowForPhone(text: string): string;
  typedDelta(from: string, to: string): string;
  textChunks(text: string, max?: number): string[];
  liveTyper(io: {
    send(
      method: string,
      params: Record<string, unknown>,
      rid: string,
    ): Promise<Outcome>;
    newId(): string;
    failed(lost: Lost): void;
  }): Typer;
  phonePrefs(saved: unknown): Record<string, unknown>;
  deeperLines(depth: number, have: number): number;
  readAddress(search: string, hash: string): Address;
  telegramPairKey(text: string): string | null;
  telegramProblem(status: number): string;
  answerMenu(
    guards: Map<number, unknown>,
    leaf: number,
    key: string,
    keys: string[],
    io: {
      send(name: string, rid: string): Promise<Outcome>;
      now(): number;
      retryMs: number;
      newId(): string;
      idsSent(): number;
    },
  ): Promise<string>;
};

// The phone page's own file, run as the browser runs it: a plain script on the global object.
function load(): Helpers {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/screen.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxScreen?: Helpers; URLSearchParams: unknown } = {
    URLSearchParams,
  };
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxScreen) throw new Error("screen.js did not load");
  return sandbox.TeraxScreen;
}

const screen = load();
const plain = <T>(value: T): T => JSON.parse(JSON.stringify(value));
const DEL = "\x7f";

describe("answerKeys", () => {
  const permission = [
    " Do you want to proceed?",
    " ❯ 1. Yes",
    "   2. Yes, and don't ask again",
    "   3. No, and tell Claude what to do differently (esc)",
  ].join("\n");

  it("presses the option's own digit for Claude, whatever the card looks like", () => {
    const found = screen.choices(permission);
    if (!found) throw new Error("no menu");
    expect(found.numbered).toBe(true);
    expect(plain(screen.answerKeys(found, 2, "claude"))).toEqual(["3"]);
    expect(plain(screen.answerKeys(found, 0, "claude"))).toEqual(["1"]);
  });

  it("keeps arrows when the agent is unknown", () => {
    const found = screen.choices(permission);
    if (!found) throw new Error("no menu");
    expect(plain(screen.answerKeys(found, 1, undefined))).toEqual([
      "down",
      "enter",
    ]);
  });

  it("keeps arrows and Enter for agents not known to take a digit", () => {
    const found = screen.choices(permission);
    if (!found) throw new Error("no menu");
    expect(plain(screen.answerKeys(found, 2, "codex"))).toEqual([
      "down",
      "down",
      "enter",
    ]);
  });

  it("falls back to arrows where a digit would press nothing or the wrong thing", () => {
    const trust = screen.choices(
      [
        "Is this a project you trust?",
        "",
        "❯ No, exit",
        "  Yes, I trust this folder",
        "",
        "Enter to confirm · Esc to cancel",
      ].join("\n"),
    );
    if (!trust) throw new Error("no menu");
    // Numbers the menu does not show are ours; its digits do nothing there.
    expect(trust.numbered).toBe(false);
    expect(plain(screen.answerKeys(trust, 1, "claude"))).toEqual([
      "down",
      "enter",
    ]);
    const typed: Menu = {
      numbered: true,
      selected: 0,
      options: [
        { label: "Red", detail: "", number: 1, checked: null, typed: false },
        {
          label: "Type something.",
          detail: "",
          number: 2,
          checked: null,
          typed: true,
        },
      ],
    };
    // The free-text row only takes the pointer.
    expect(plain(screen.answerKeys(typed, 1, "claude"))).toEqual(["down"]);
    const multi: Menu = {
      numbered: true,
      selected: 0,
      options: [
        { label: "macOS", detail: "", number: 1, checked: true, typed: false },
        { label: "Linux", detail: "", number: 2, checked: false, typed: false },
        {
          label: "Next",
          detail: "",
          number: null,
          checked: null,
          typed: false,
        },
      ],
    };
    expect(plain(screen.answerKeys(multi, 1, "claude"))).toEqual([
      "down",
      "enter",
    ]);
    expect(plain(screen.answerKeys(multi, 2, "claude"))).toEqual([
      "down",
      "down",
      "enter",
    ]);
    const long: Menu = {
      numbered: true,
      selected: 0,
      options: Array.from({ length: 11 }, (_, i) => ({
        label: `Option ${i + 1}`,
        detail: "",
        number: i + 1,
        checked: null,
        typed: false,
      })),
    };
    expect(plain(screen.answerKeys(long, 8, "claude"))).toEqual(["9"]);
    const tenth = plain(screen.answerKeys(long, 9, "claude"));
    expect(tenth[tenth.length - 1]).toBe("enter");
    expect(plain(screen.answerKeys(long, 42, "claude"))).toEqual([]);
  });

  it("holds a digit answer like an Enter answer, so it is not sent twice", async () => {
    const guards = new Map<number, unknown>();
    const sent: string[] = [];
    const io = {
      send: async (name: string) => {
        sent.push(name);
        return true;
      },
      now: () => 1000,
      retryMs: 8000,
      newId: () => "id",
      idsSent: () => 1,
    };
    expect(await screen.answerMenu(guards, 7, "menu", ["2"], io)).toBe("sent");
    expect(guards.has(7)).toBe(true);
    expect(await screen.answerMenu(guards, 7, "menu", ["2"], io)).toBe(
      "blocked",
    );
    expect(sent).toEqual(["2"]);
    // Arrows alone still only move the pointer and leave the menu open.
    expect(await screen.answerMenu(guards, 8, "menu", ["down"], io)).toBe(
      "sent",
    );
    expect(guards.has(8)).toBe(false);
  });
});

describe("reflow", () => {
  it("drops box borders, rules, wide gaps and repeated blank lines", () => {
    const text = [
      "╭──────────────────────────────────────╮",
      "│ Welcome to Claude Code               │",
      "│                                      │",
      "│   cwd: /Users/me/project             │",
      "╰──────────────────────────────────────╯",
      "",
      "",
      "",
      "name        size     modified",
      "▌ quoted line",
      "──────",
    ].join("\n");
    expect(screen.reflowForPhone(text)).toBe(
      [
        "────────────────",
        "Welcome to Claude Code",
        "",
        "  cwd: /Users/me/project",
        "────────────────",
        "",
        "name  size  modified",
        "quoted line",
        "──────",
      ].join("\n"),
    );
  });

  it("keeps the screen line each row came from", () => {
    const rows = plain(screen.reflowLines(["a", "", "", "", "b   ", "│ c │"]));
    expect(rows).toEqual([
      { text: "a", line: 0 },
      { text: "", line: 1 },
      { text: "b", line: 4 },
      { text: "c", line: 5 },
    ]);
  });

  it("leaves ordinary text and a short gap alone", () => {
    expect(screen.reflowForPhone("$ ls -la\nfoo  bar")).toBe(
      "$ ls -la\nfoo  bar",
    );
    expect(screen.reflowForPhone("")).toBe("");
  });
});

describe("typedDelta", () => {
  it("appends, deletes and replaces from the first difference", () => {
    expect(screen.typedDelta("", "ls")).toBe("ls");
    expect(screen.typedDelta("ls", "ls -la")).toBe(" -la");
    expect(screen.typedDelta("ls -la", "ls")).toBe(DEL.repeat(4));
    expect(screen.typedDelta("same", "same")).toBe("");
  });

  it("retypes from a change in the middle of the line", () => {
    expect(screen.typedDelta("hello world", "hello, world")).toBe(
      `${DEL.repeat(6)}, world`,
    );
    expect(screen.typedDelta("git comit -m x", "git commit -m x")).toBe(
      `${DEL.repeat(7)}mit -m x`,
    );
  });

  it("counts one DEL per code point, never splitting a surrogate pair", () => {
    expect(screen.typedDelta("hi 😀", "hi ")).toBe(DEL);
    expect(screen.typedDelta("hi ", "hi 😀")).toBe("😀");
    expect(screen.typedDelta("a😀b", "a😁b")).toBe(`${DEL.repeat(2)}😁b`);
    expect(screen.typedDelta("привет", "приве")).toBe(DEL);
    expect(screen.typedDelta("日本", "日本語")).toBe("語");
    // A family emoji is several code points; each takes its own DEL.
    expect(screen.typedDelta("👨‍👩‍👧", "")).toBe(DEL.repeat(5));
  });
});

describe("textChunks", () => {
  it("splits long text without breaking a surrogate pair", () => {
    expect(plain(screen.textChunks("abcdef", 4))).toEqual(["abcd", "ef"]);
    expect(plain(screen.textChunks("abc😀", 4))).toEqual(["abc", "😀"]);
    expect(plain(screen.textChunks("", 4))).toEqual([]);
    const long = "x".repeat(9000);
    expect(screen.textChunks(long).map((piece) => piece.length)).toEqual([
      4000, 4000, 1000,
    ]);
  });
});

type Call = { method: string; params: Record<string, unknown>; rid: string };

/** A fake Terax whose answers the test releases one by one. */
function fakeTerax() {
  const calls: Call[] = [];
  const pending: ((outcome: Outcome) => void)[] = [];
  const lost: Lost[] = [];
  let ids = 0;
  const typer = screen.liveTyper({
    send: (method, params, rid) =>
      new Promise((resolve) => {
        calls.push({ method, params: plain(params), rid });
        pending.push(resolve);
      }),
    newId: () => {
      ids += 1;
      return `r${ids}`;
    },
    failed: (info) => lost.push(plain(info)),
  });
  const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
  const answer = async (outcome: Outcome = true) => {
    const next = pending.shift();
    if (!next) throw new Error("nothing in flight");
    next(outcome);
    await flush();
  };
  return { typer, calls, pending, lost, answer, flush };
}

describe("liveTyper", () => {
  it("keeps one request in flight and sends what was typed meanwhile as one delta", async () => {
    const t = fakeTerax();
    t.typer.input("l");
    t.typer.input("ls");
    t.typer.input("ls ");
    t.typer.input("ls -");
    await t.flush();
    expect(t.calls).toHaveLength(1);
    expect(t.calls[0].params).toEqual({ text: "l", enter: false });
    await t.answer();
    expect(t.calls).toHaveLength(2);
    expect(t.calls[1].params).toEqual({ text: "s -", enter: false });
    t.typer.input("ls");
    await t.answer();
    expect(t.calls[2].params).toEqual({ text: DEL.repeat(2), enter: false });
    await t.answer();
    expect(t.typer.idle()).toBe(true);
    expect(new Set(t.calls.map((call) => call.rid)).size).toBe(3);
  });

  it("sends Enter after the text before it, then types afresh", async () => {
    const t = fakeTerax();
    t.typer.input("echo hi");
    const entered = t.typer.press("enter");
    t.typer.input("p");
    await t.answer();
    expect(t.calls[1]).toMatchObject({
      method: "key",
      params: { key: "enter" },
    });
    await t.answer();
    expect(await entered).toBe(true);
    expect(t.calls[2].params).toEqual({ text: "p", enter: false });
    await t.answer();
    expect(t.calls.map((call) => call.method)).toEqual(["send", "key", "send"]);
    expect(t.typer.idle()).toBe(true);
  });

  it("sends only the key when nothing was typed", async () => {
    const t = fakeTerax();
    const pressed = t.typer.press("up");
    await t.flush();
    expect(t.calls).toEqual([
      { method: "key", params: { key: "up" }, rid: "r1" },
    ]);
    await t.answer({ ok: true });
    expect(await pressed).toBe(true);
  });

  it("stops at a request Terax did not confirm and says what was not confirmed", async () => {
    const t = fakeTerax();
    t.typer.input("rm -rf build");
    const entered = t.typer.press("enter");
    t.typer.input("next");
    await t.answer({ ok: false, code: null });
    expect(await entered).toBe(false);
    expect(t.typer.failed()).toBe(true);
    expect(t.lost).toEqual([{ text: "rm -rf build next", keys: ["enter"] }]);
    // Nothing more goes out from a guess, and later input is ignored.
    t.typer.input("more");
    expect(await t.typer.press("enter")).toBe(false);
    await t.flush();
    expect(t.calls).toHaveLength(1);
  });

  it("treats a thrown send as not confirmed", async () => {
    const lost: Lost[] = [];
    const typer = screen.liveTyper({
      send: () => Promise.reject(new Error("offline")),
      newId: () => "r",
      failed: (info) => lost.push(plain(info)),
    });
    typer.input("x");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(lost).toEqual([{ text: "x", keys: [] }]);
  });

  it("finishes what was typed after it is frozen and takes nothing new", async () => {
    const t = fakeTerax();
    t.typer.input("ab");
    t.typer.freeze();
    t.typer.input("abc");
    expect(await t.typer.press("enter")).toBe(false);
    await t.answer();
    expect(t.calls.map((call) => call.params)).toEqual([
      { text: "ab", enter: false },
    ]);
    expect(t.typer.idle()).toBe(true);
  });

  it("sends text with line breaks as one paste without Enter, after what was typed", async () => {
    const t = fakeTerax();
    t.typer.input("echo a");
    await t.flush();
    const pasted = t.typer.paste("echo a\r\necho b\necho c");
    t.typer.input("x");
    await t.answer();
    expect(t.calls[1]).toMatchObject({
      method: "send",
      params: { text: "\necho b\necho c", enter: false },
    });
    await t.answer();
    expect(await pasted).toBe(true);
    expect(t.calls[2].params).toEqual({ text: "x", enter: false });
    await t.answer();
    expect(t.calls.some((call) => call.method === "key")).toBe(false);
    expect(t.typer.idle()).toBe(true);
  });

  it("keeps only the shared start of the box when a paste replaced its end", async () => {
    const t = fakeTerax();
    t.typer.input("abcd");
    await t.answer();
    const pasted = t.typer.paste("abX\nYcd");
    await t.answer();
    expect(t.calls[1].params).toEqual({ text: DEL.repeat(2), enter: false });
    await t.answer();
    expect(t.calls[2].params).toEqual({ text: "X\nYcd", enter: false });
    expect(await pasted).toBe(true);
  });

  it("names a paste that was not confirmed", async () => {
    const t = fakeTerax();
    const pasted = t.typer.paste("one\ntwo");
    await t.answer({ ok: false, code: null });
    expect(await pasted).toBe(false);
    expect(t.lost).toEqual([{ text: "one\ntwo", keys: [] }]);
  });

  it("splits a very long delta into several requests", async () => {
    const t = fakeTerax();
    t.typer.input("y".repeat(4500));
    await t.flush();
    await t.answer();
    expect(t.calls.map((call) => (call.params.text as string).length)).toEqual([
      4000, 500,
    ]);
    await t.answer();
    expect(t.typer.idle()).toBe(true);
  });
});

describe("phonePrefs", () => {
  it("defaults to cards, no reflow, live typing on, the strip and the terminal's mono", () => {
    expect(plain(screen.phonePrefs(null))).toEqual({
      answerStyle: "cards",
      reflow: false,
      liveTyping: true,
      keysLayout: "strip",
      openIn: "space",
      chatFont: "terminal",
      chatSize: "m",
      termFont: "system",
    });
  });

  it("keeps valid saved choices and drops unknown ones", () => {
    expect(
      plain(
        screen.phonePrefs({
          answerStyle: "numbers",
          reflow: true,
          liveTyping: false,
          keysLayout: "pad",
          openIn: "terminal",
          chatFont: "serif",
          chatSize: "l",
          termFont: "jetbrains",
        }),
      ),
    ).toEqual({
      answerStyle: "numbers",
      reflow: true,
      liveTyping: false,
      keysLayout: "pad",
      openIn: "terminal",
      chatFont: "serif",
      chatSize: "l",
      termFont: "jetbrains",
    });
    expect(
      plain(
        screen.phonePrefs({
          answerStyle: "tiles",
          reflow: "yes",
          liveTyping: 0,
          keysLayout: "grid",
          openIn: "/tmp",
          chatFont: "Comic Sans",
          chatSize: "xl",
          termFont: "serif",
        }),
      ),
    ).toEqual({
      answerStyle: "cards",
      reflow: false,
      liveTyping: true,
      keysLayout: "strip",
      openIn: "space",
      chatFont: "terminal",
      chatSize: "m",
      termFont: "system",
    });
  });

  it("gives a page saved before the font choices the defaults and keeps what it had", () => {
    const prefs = screen.phonePrefs({
      liveTyping: false,
      keysLayout: "pad",
      fontSize: 12,
    });
    expect([prefs.chatFont, prefs.chatSize, prefs.termFont]).toEqual([
      "terminal",
      "m",
      "system",
    ]);
    expect([prefs.liveTyping, prefs.keysLayout]).toEqual([false, "pad"]);
    for (const font of [
      "terminal",
      "jetbrains",
      "system",
      "rounded",
      "serif",
    ]) {
      expect(screen.phonePrefs({ chatFont: font }).chatFont).toBe(font);
    }
  });

  it("keeps live typing off from the earlier page that saved only that", () => {
    expect(
      screen.phonePrefs({ fontSize: 0, wrap: true, liveTyping: false })
        .liveTyping,
    ).toBe(false);
  });
});

describe("deeperLines", () => {
  it("asks for more only while the history fills what was asked", () => {
    expect(screen.deeperLines(400, 400)).toBe(1000);
    expect(screen.deeperLines(400, 399)).toBe(1000);
    expect(screen.deeperLines(1000, 1000)).toBe(3000);
    expect(screen.deeperLines(3000, 3000)).toBe(3000);
    expect(screen.deeperLines(400, 120)).toBe(400);
    expect(screen.deeperLines(400, Number.NaN)).toBe(400);
  });
});

describe("readAddress", () => {
  const key = "a".repeat(64);

  it("reads a pairing code, a terminal and the Mac view from the fragment", () => {
    expect(plain(screen.readAddress("", `#k=${key}`))).toEqual({
      key,
      leaf: null,
      view: null,
      telegram: null,
      fromTelegram: false,
    });
    expect(screen.readAddress("", "#leaf=12").leaf).toBe(12);
    expect(screen.readAddress("", "#view=mac").view).toBe("mac");
    expect(screen.readAddress("", "#view=settings").view).toBeNull();
  });

  it("opens a terminal from a Telegram alert's query", () => {
    const address = screen.readAddress("?leaf=7", "");
    expect(address.leaf).toBe(7);
    expect(address.fromTelegram).toBe(false);
    expect(screen.readAddress("?leaf=7", "#leaf=9").leaf).toBe(9);
  });

  it("refuses malformed values", () => {
    expect(screen.readAddress("?leaf=-1", "").leaf).toBeNull();
    expect(screen.readAddress("?leaf=1e3", "").leaf).toBeNull();
    expect(screen.readAddress("?leaf=1234567890", "").leaf).toBeNull();
    expect(screen.readAddress("", "#k=ABC").key).toBeNull();
    expect(screen.readAddress("", `#k=${"A".repeat(64)}`).key).toBeNull();
  });

  it("reads Telegram's launch data from the fragment, decoded once", () => {
    const initData =
      "query_id=AAE&user=%7B%22id%22%3A42%2C%22first_name%22%3A%22Zak%22%7D&auth_date=1766000000&hash=abc123";
    const hash = `#tgWebAppData=${encodeURIComponent(initData)}&tgWebAppVersion=8.0&tgWebAppPlatform=ios`;
    const address = screen.readAddress("?tg=1", hash);
    expect(address.telegram).toBe(initData);
    expect(address.fromTelegram).toBe(true);
    expect(screen.readAddress("?tg=1", "").fromTelegram).toBe(true);
    expect(screen.readAddress("", "").fromTelegram).toBe(false);
  });

  it("drops launch data that could not go in a header", () => {
    expect(screen.readAddress("", "#tgWebAppData=a%0Ab").telegram).toBeNull();
    expect(
      screen.readAddress("", `#tgWebAppData=${"x".repeat(9000)}`).telegram,
    ).toBeNull();
    expect(screen.readAddress("", "#tgWebAppData=").telegram).toBeNull();
  });
});

describe("Telegram pairing replies", () => {
  it("takes only a well formed one-time code", () => {
    const k = "0123456789abcdef".repeat(4);
    expect(screen.telegramPairKey(JSON.stringify({ k, ttl: 120000 }))).toBe(k);
    expect(screen.telegramPairKey(JSON.stringify({ k: k.toUpperCase() }))).toBe(
      null,
    );
    expect(screen.telegramPairKey(JSON.stringify({ k: "abc" }))).toBeNull();
    expect(screen.telegramPairKey("not json")).toBeNull();
    expect(screen.telegramPairKey("null")).toBeNull();
  });

  it("says why a sign-in was refused", () => {
    expect(screen.telegramProblem(404)).toMatch(/Telegram sign-in is off/);
    expect(screen.telegramProblem(401)).toMatch(/expired or was already used/);
    expect(screen.telegramProblem(429)).toMatch(/Wait a minute/);
    expect(screen.telegramProblem(0)).toMatch(/Could not reach Terax/);
    expect(screen.telegramProblem(500)).toMatch(/could not sign this phone in/);
  });
});
