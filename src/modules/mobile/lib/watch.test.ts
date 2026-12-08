import { describe, expect, it } from "vitest";
import { MAX_SCREEN_LINES } from "./protocol";
import { MAX_WATCH_MS, parseWatch, versionOf } from "./watch";

describe("parseWatch", () => {
  it("reads a full request", () => {
    expect(
      parseWatch({
        watcher: "abc-1",
        leaf: 4,
        lines: 300,
        view: "chat",
        since: { screen: "s", list: "l", chat: "c", decisions: "d", dash: "a" },
        wait: 20000,
        dash: true,
        seen: [4, 9],
      }),
    ).toEqual({
      watcher: "abc-1",
      leaf: 4,
      lines: 300,
      view: "chat",
      since: { screen: "s", list: "l", chat: "c", decisions: "d", dash: "a" },
      wait: 20000,
      dash: true,
      seen: [4, 9],
    });
  });

  it("keeps only pane numbers in seen, and only a few", () => {
    const seen = (value: unknown) =>
      parseWatch({ watcher: "w", seen: value }).seen;
    expect(seen(undefined)).toEqual([]);
    expect(seen("4")).toEqual([]);
    expect(seen([1, "2", 3.5, null, 7])).toEqual([1, 7]);
    expect(seen(Array.from({ length: 100 }, (_, i) => i))).toHaveLength(32);
  });

  it("clamps and defaults everything but the watcher", () => {
    const request = parseWatch({
      watcher: "w",
      leaf: "4",
      lines: 99999,
      view: "other",
      since: { screen: 3, list: "x".repeat(200) },
      wait: 10 ** 9,
    });
    expect(request).toMatchObject({
      leaf: null,
      lines: MAX_SCREEN_LINES,
      view: "terminal",
      wait: MAX_WATCH_MS,
      since: {
        screen: null,
        list: null,
        chat: null,
        decisions: null,
        dash: null,
      },
      dash: false,
    });
    expect(parseWatch({ watcher: "w", wait: -5 }).wait).toBe(0);
  });

  it("requires a well-formed watcher id", () => {
    for (const watcher of [undefined, "", "a b", "x".repeat(65), "../x", 5]) {
      expect(() => parseWatch({ watcher })).toThrow();
    }
    expect(() => parseWatch(null)).toThrow();
  });
});

describe("versionOf", () => {
  it("changes with the value and is stable otherwise", () => {
    expect(versionOf({ a: 1 })).toBe(versionOf({ a: 1 }));
    expect(versionOf({ a: 1 })).not.toBe(versionOf({ a: 2 }));
    expect(versionOf([])).not.toBe(versionOf([1]));
  });
});
