import type { Tab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it, vi } from "vitest";
import {
  describeTerminals,
  keySequence,
  MAX_SCREEN_LINES,
  MAX_SCROLL_STEPS,
  MAX_SEND_CHARS,
  closeRefusal,
  failedReply,
  MobileRequestError,
  openFromCwd,
  parseOpen,
  parseScreen,
  parseScroll,
  parseSend,
  privateLeafIds,
  requireTerminal,
  screenHash,
} from "./protocol";

function terminal(id: number, extra: Record<string, unknown> = {}): Tab {
  return {
    id,
    kind: "terminal",
    spaceId: "a",
    title: `t${id}`,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
    ...extra,
  } as unknown as Tab;
}

const split = terminal(3, {
  spaceId: "a",
  paneTree: {
    kind: "split",
    id: 99,
    dir: "row",
    children: [
      { kind: "leaf", id: 31 },
      { kind: "leaf", id: 32 },
    ],
    sizes: [50, 50],
  },
  activeLeafId: 32,
});

const SPACES = [
  { id: "b", name: "Work" },
  { id: "a", name: "Home" },
];

describe("describeTerminals", () => {
  it("lists every non-private leaf grouped by space order", () => {
    const tabs = [
      terminal(1),
      terminal(2, { private: true }),
      terminal(4, { cold: true, spaceId: "b" }),
      split,
      terminal(6, { spaceId: "gone" }),
      { id: 5, kind: "editor", title: "e", path: "/x" } as unknown as Tab,
    ];
    const list = describeTerminals(
      tabs,
      3,
      { 32: { agent: "claude", status: "waiting" } },
      (a) => a.toUpperCase(),
      SPACES,
      (a) => (a === "claude" ? "claude" : ""),
    );
    expect(list.map((t) => t.leaf)).toEqual([40, 10, 31, 32, 60]);
    expect(list[0]).toMatchObject({ space: "Work", cold: true, tab: 4 });
    expect(list[1]).toMatchObject({ space: "Home", cold: false });
    expect(list[3]).toMatchObject({
      title: "t3 2",
      active: true,
      agent: "CLAUDE",
      agentKey: "claude",
      agentStatus: "waiting",
    });
    expect(list[0].agentKey).toBeNull();
    expect(list[2].active).toBe(false);
    expect(list[4].space).toBe("Default");
    expect(list[0]).not.toHaveProperty("project");
  });

  it("names each pane's project folder, the pane's own before the tab's", () => {
    const tabs = [
      terminal(1, {
        cwd: "/Users/me/projects/terax-ai",
        paneTree: {
          kind: "split",
          id: 9,
          dir: "row",
          children: [
            { kind: "leaf", id: 10, cwd: "C:\\work\\api\\" },
            { kind: "leaf", id: 11 },
          ],
        },
      }),
      terminal(2, { cwd: "/" }),
    ];
    const list = describeTerminals(tabs, 1, {}, (a) => a, SPACES);
    expect(list.map((t) => t.project)).toEqual(["api", "terax-ai", undefined]);
  });

  it("places the panes of a split tab and leaves lone panes plain", () => {
    const list = describeTerminals(
      [terminal(1), split],
      3,
      {},
      (a) => a,
      SPACES,
    );
    expect(list[0]).not.toHaveProperty("pane");
    expect(list[0]).not.toHaveProperty("tabTitle");
    expect(list.slice(1)).toMatchObject([
      { leaf: 31, tab: 3, tabTitle: "t3", pane: [0, 0, 0.5, 1] },
      { leaf: 32, tab: 3, tabTitle: "t3", pane: [0.5, 0, 0.5, 1] },
    ]);
  });

  it("places the panes of a cold tab too", () => {
    const cold = { ...split, cold: true } as Tab;
    const list = describeTerminals([cold], 1, {}, (a) => a, SPACES);
    expect(list.map((t) => [t.cold, t.pane])).toEqual([
      [true, [0, 0, 0.5, 1]],
      [true, [0.5, 0, 0.5, 1]],
    ]);
  });
});

describe("privateLeafIds", () => {
  it("lists every pane of private terminal tabs, sorted", () => {
    const privateSplit = { ...split, private: true } as Tab;
    const tabs = [
      terminal(7, { private: true }),
      terminal(1),
      privateSplit,
      { id: 5, kind: "editor", title: "e", path: "/x" } as unknown as Tab,
    ];
    expect(privateLeafIds(tabs)).toEqual([31, 32, 70]);
    expect(privateLeafIds([terminal(1)])).toEqual([]);
  });
});

describe("request parsing", () => {
  const allowed = describeTerminals([terminal(1)], 1, {}, (a) => a, SPACES);

  it("only accepts listed leaves", () => {
    expect(requireTerminal({ leaf: 10 }, allowed).tab).toBe(1);
    expect(() => requireTerminal({ leaf: 20 }, allowed)).toThrow();
    expect(() => requireTerminal({ leaf: "10" }, allowed)).toThrow();
    expect(() => requireTerminal(null, allowed)).toThrow();
  });

  it("clamps screen lines", () => {
    expect(MAX_SCREEN_LINES).toBe(3000);
    expect(parseScreen({ lines: 3000 }).lines).toBe(3000);
    expect(parseScreen({ lines: 5000 }).lines).toBe(MAX_SCREEN_LINES);
    expect(parseScreen({ lines: 0 }).lines).toBe(1);
    expect(parseScreen({}).lines).toBe(200);
    expect(parseScreen({ since: 3 }).since).toBeNull();
  });

  it("validates send payloads", () => {
    expect(parseSend({ text: "ls", enter: true })).toEqual({
      text: "ls",
      enter: true,
    });
    expect(parseSend({ text: "y", enter: "yes" }).enter).toBe(false);
    expect(() => parseSend({ text: 1 })).toThrow();
    expect(() => parseSend({ text: "a".repeat(MAX_SEND_CHARS + 1) })).toThrow();
  });

  it("maps only allowlisted keys", () => {
    expect(keySequence({ key: "enter" })).toBe("\r");
    expect(keySequence({ key: "ctrl-c" })).toBe("\x03");
    expect(() => keySequence({ key: "toString" })).toThrow();
    expect(() => keySequence({ key: "__proto__" })).toThrow();
    expect(() => keySequence({ key: "f13" })).toThrow();
  });

  it("types the digits 1 to 9 for numbered answer buttons, and nothing else numeric", () => {
    for (let digit = 1; digit <= 9; digit++) {
      expect(keySequence({ key: String(digit) })).toBe(String(digit));
    }
    for (const key of ["0", "10", 1, "1\r", " 1"]) {
      expect(() => keySequence({ key })).toThrow(MobileRequestError);
    }
  });

  it("accepts only bounded nonzero whole scroll steps", () => {
    expect(parseScroll({ steps: -3 })).toBe(-3);
    expect(parseScroll({ steps: MAX_SCROLL_STEPS })).toBe(MAX_SCROLL_STEPS);
    for (const steps of [0, 1.5, "2", null, MAX_SCROLL_STEPS + 1, -1e9])
      expect(() => parseScroll({ steps })).toThrow(MobileRequestError);
    expect(() => parseScroll(null)).toThrow(MobileRequestError);
  });
});

describe("screenHash", () => {
  it("changes with text or width", () => {
    expect(screenHash("abc", 80)).toBe(screenHash("abc", 80));
    expect(screenHash("abc", 80)).not.toBe(screenHash("abd", 80));
    expect(screenHash("abc", 80)).not.toBe(screenHash("abc", 100));
  });
});

describe("parseOpen", () => {
  const spaces = [
    { id: "s1", name: "Terax" },
    { id: "s2", name: "MenuTools" },
  ];
  const launchers = [
    { id: "claude", label: "Claude" },
    { id: "codex", label: "Codex" },
  ];

  it("accepts a known space with a shell or a known launcher", () => {
    expect(parseOpen({ space: "s2" }, spaces, launchers)).toEqual({
      spaceId: "s2",
      launcher: null,
      from: null,
    });
    expect(
      parseOpen({ space: "s1", launcher: "codex" }, spaces, launchers),
    ).toEqual({ spaceId: "s1", launcher: "codex", from: null });
  });

  it("accepts `from` only for a listed terminal", () => {
    const listed = describeTerminals([terminal(1)], 1, {}, (a) => a, SPACES);
    expect(
      parseOpen({ space: "s1", from: 10 }, spaces, launchers, listed),
    ).toEqual({ spaceId: "s1", launcher: null, from: 10 });
    expect(
      parseOpen(
        { space: "s1", launcher: "claude", from: 10 },
        spaces,
        launchers,
        listed,
      ).from,
    ).toBe(10);
    for (const from of [11, "10", 1.5, true]) {
      expect(() =>
        parseOpen({ space: "s1", from }, spaces, launchers, listed),
      ).toThrow("terminal is not available");
    }
    expect(() =>
      parseOpen({ space: "s1", from: 10 }, spaces, launchers),
    ).toThrow(MobileRequestError);
  });

  it("refuses unknown spaces, unknown launchers and raw commands", () => {
    expect(() => parseOpen({ space: "nope" }, spaces, launchers)).toThrow(
      MobileRequestError,
    );
    expect(() =>
      parseOpen({ space: "s1", launcher: "rm -rf ~" }, spaces, launchers),
    ).toThrow("unknown agent");
    expect(() => parseOpen("s1", spaces, launchers)).toThrow(
      MobileRequestError,
    );
  });
});

describe("openFromCwd", () => {
  const tabs = [
    terminal(1, {
      cwd: "/tab",
      paneTree: { kind: "leaf", id: 10, cwd: "/pane" },
    }),
    terminal(2, { cwd: "/two", spaceId: "wsl" }),
    terminal(4, { private: true, cwd: "/secret" }),
    terminal(5),
  ];
  const sameEnv = (a: string, b: string) => a === b;
  const none = () => null;

  it("prefers the shell's live folder, then the pane's, then the tab's", () => {
    expect(openFromCwd(tabs, 10, "a", () => "/live", sameEnv)).toBe("/live");
    expect(openFromCwd(tabs, 10, "a", none, sameEnv)).toBe("/pane");
    expect(openFromCwd(tabs, 20, "wsl", none, sameEnv)).toBe("/two");
  });

  it("refuses private, unknown and folderless terminals", () => {
    expect(() => openFromCwd(tabs, 40, "a", none, sameEnv)).toThrow(
      "terminal is not available",
    );
    expect(() => openFromCwd(tabs, 99, "a", none, sameEnv)).toThrow(
      "terminal is not available",
    );
    expect(() => openFromCwd(tabs, 50, "a", none, sameEnv)).toThrow(
      "folder yet",
    );
  });

  it("refuses a folder from another kind of workspace", () => {
    expect(() => openFromCwd(tabs, 20, "a", none, sameEnv)).toThrow(
      "another kind of workspace",
    );
    expect(openFromCwd(tabs, 20, "a", none, () => true)).toBe("/two");
  });
});

describe("closeRefusal", () => {
  const tab = (id: number, spaceId: string, paneTree: unknown): Tab =>
    ({
      id,
      kind: "terminal",
      spaceId,
      title: "t",
      paneTree,
      activeLeafId: 0,
    }) as unknown as Tab;
  const leaf = (id: number) => ({ kind: "leaf", id });
  const split = {
    kind: "split",
    id: 99,
    direction: "row",
    sizes: [50, 50],
    children: [leaf(2), leaf(3)],
  };

  it("closes a pane of a split, or a tab whose space has another tab", () => {
    expect(closeRefusal([tab(1, "a", split)], 2)).toBeNull();
    expect(
      closeRefusal([tab(1, "a", leaf(4)), tab(5, "a", leaf(6))], 4),
    ).toBeNull();
  });

  it("keeps the last tab of a space and refuses unknown terminals", () => {
    expect(
      closeRefusal([tab(1, "a", leaf(4)), tab(5, "b", leaf(6))], 4),
    ).toMatch("last tab");
    expect(closeRefusal([tab(1, "a", leaf(4))], 42)).toBe(
      "terminal is not available",
    );
  });
});

describe("failedReply", () => {
  it("tells Terax when part of a request already reached the terminal", () => {
    const refused = new MobileRequestError("terminal is not accepting input");
    expect(failedReply(refused)).toEqual({
      ok: false,
      error: "terminal is not accepting input",
      partial: false,
    });
    refused.partial = true;
    expect(failedReply(refused).partial).toBe(true);
  });

  it("never words an unexpected failure for the phone", () => {
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    expect(failedReply(new Error("secret path"))).toEqual({
      ok: false,
      error: "request failed",
    });
    quiet.mockRestore();
  });
});
