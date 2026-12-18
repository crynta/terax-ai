import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  normalizeTerminalTitle,
  TerminalTitleTracker,
  TITLE_MIN_INTERVAL_MS,
  useTerminalTitleStore,
} from "./terminalTitles";

describe("normalizeTerminalTitle", () => {
  it("strips Claude Code spinner glyphs", () => {
    expect(normalizeTerminalTitle("✳ Fix login bug")).toBe("Fix login bug");
    expect(normalizeTerminalTitle("✻  Fix login bug")).toBe("Fix login bug");
  });

  it("strips braille spinner frames", () => {
    expect(normalizeTerminalTitle("⠋ Refactor parser")).toBe("Refactor parser");
    expect(normalizeTerminalTitle("⠂⠐ Refactor parser")).toBe(
      "Refactor parser",
    );
  });

  it("strips leading emoji and bullets but keeps paths", () => {
    expect(normalizeTerminalTitle("🤖 · codex")).toBe("codex");
    expect(normalizeTerminalTitle("~/projects/terax")).toBe("~/projects/terax");
    expect(normalizeTerminalTitle("user@host: ~")).toBe("user@host: ~");
  });

  it("removes control characters and collapses whitespace", () => {
    expect(normalizeTerminalTitle("  vim\u0007  main.rs \n")).toBe(
      "vim main.rs",
    );
  });

  it("returns empty for glyph-only titles", () => {
    expect(normalizeTerminalTitle("⠋")).toBe("");
    expect(normalizeTerminalTitle("   ")).toBe("");
  });

  it("caps stored length", () => {
    expect(Array.from(normalizeTerminalTitle("x".repeat(1000)))).toHaveLength(
      256,
    );
  });
});

describe("TerminalTitleTracker", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  function tracker() {
    const published: (string | null)[] = [];
    const t = new TerminalTitleTracker((title) => published.push(title));
    return { t, published };
  }

  it("publishes the first title immediately", () => {
    const { t, published } = tracker();
    t.setTitle("✳ Claude Code");
    expect(published).toEqual(["Claude Code"]);
  });

  it("ignores spinner frames that normalize to the same title", () => {
    const { t, published } = tracker();
    for (const frame of ["⠋", "⠙", "⠹", "⠸", "⠼"]) {
      t.setTitle(`${frame} Fix tests`);
      vi.advanceTimersByTime(80);
    }
    vi.advanceTimersByTime(1000);
    expect(published).toEqual(["Fix tests"]);
  });

  it("throttles real changes and keeps the latest", () => {
    const { t, published } = tracker();
    t.setTitle("a");
    t.setTitle("b");
    t.setTitle("c");
    expect(published).toEqual(["a"]);
    vi.advanceTimersByTime(TITLE_MIN_INTERVAL_MS);
    expect(published).toEqual(["a", "c"]);
  });

  it("publishes at most four times per second", () => {
    const { t, published } = tracker();
    for (let i = 0; i < 100; i++) {
      t.setTitle(`title ${i}`);
      vi.advanceTimersByTime(10);
    }
    expect(published.length).toBeLessThanOrEqual(5);
    vi.advanceTimersByTime(TITLE_MIN_INTERVAL_MS);
    expect(published[published.length - 1]).toBe("title 99");
  });

  it("drops a title set by a command when the command ends", () => {
    const { t, published } = tracker();
    t.setRunning(true);
    t.setTitle("Claude Code");
    t.setRunning(false);
    vi.advanceTimersByTime(TITLE_MIN_INTERVAL_MS);
    expect(published).toEqual(["Claude Code", null]);
  });

  it("keeps a title the shell set between commands", () => {
    const { t, published } = tracker();
    t.setTitle("~/projects");
    t.setRunning(true);
    t.setRunning(false);
    vi.advanceTimersByTime(1000);
    expect(published).toEqual(["~/projects"]);
  });

  it("clears on an empty title", () => {
    const { t, published } = tracker();
    t.setTitle("vim");
    vi.advanceTimersByTime(TITLE_MIN_INTERVAL_MS);
    t.setTitle("");
    expect(published).toEqual(["vim", null]);
  });

  it("reset withdraws the published title and cancels pending work", () => {
    const { t, published } = tracker();
    t.setTitle("a");
    t.setTitle("b");
    t.reset();
    vi.advanceTimersByTime(1000);
    expect(published).toEqual(["a", null]);
  });
});

describe("useTerminalTitleStore", () => {
  it("keeps the same state object for no-op updates", () => {
    const { setTitle } = useTerminalTitleStore.getState();
    setTitle(7, "vim");
    const before = useTerminalTitleStore.getState().titles;
    setTitle(7, "vim");
    setTitle(8, null);
    expect(useTerminalTitleStore.getState().titles).toBe(before);
    setTitle(7, null);
    expect(useTerminalTitleStore.getState().titles).not.toHaveProperty("7");
  });
});
