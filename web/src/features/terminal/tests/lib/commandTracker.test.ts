import { programOf } from "@/features/terminal/lib/commandTracker";
import {
  commandEnded,
  commandStarted,
} from "@/features/terminal/lib/commandTrackerLoader";
import { runningPrograms } from "@/features/terminal/lib/runningPrograms";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

describe("programOf", () => {
  it.each([
    ["claude", "claude"],
    ["claude --resume thread-id", "claude"],
    [
      "CLAUDE_CODE_FORCE_TERMINAL_IMAGES=1 command claude --resume thread-id",
      "claude",
    ],
    ["pnpm dev", "pnpm"],
    ["  cargo test --all | tee log", "cargo"],
    ["cd web && pnpm dev", "pnpm"],
    ["FOO=1 BAR='a b' ./scripts/run.sh --x", "run.sh"],
    ["sudo -u bob psql", "sudo"],
    ["sudo env A=1 /usr/bin/python3 -m http.server", "python3"],
    ["make build 2>&1", "make"],
    ["C:\\tools\\node.exe app.js", "node"],
    ["vim", "vim"],
    ['TOKEN="abc hunter2 def" run', "run"],
  ])("reads %s", (command, program) => {
    expect(programOf(command)).toBe(program);
  });

  // "hunter2" stands for a secret. No form of quoting may bring it out.
  it.each([
    "",
    'TOKEN="abc $(x) hunter2 y',
    'TOKEN=a"b hunter2 c" run',
    "TOKEN=a\\ hunter2 run",
    "TOKEN=$(cat hunter2) run",
    "TOKEN=hunter2",
    "cd 'a && hunter2 b && c",
    "'hunter2 x' y",
    '"hunter2"',
    "$hunter2 x",
    "sk-hunter2-0123456789-0123456789 x",
    "a && hunter2",
    "a; hunter2",
    "a || hunter2",
    "a & hunter2",
    "for x in hunter2; do y; done",
    "while hunter2",
    "cmdline_url=curl%20hunter2",
    "(hunter2)",
  ])("says nothing about %s", (command) => {
    expect(programOf(command)).toBeUndefined();
  });

  it.each([
    "mysql -phunter2 db",
    "curl -H 'Authorization: hunter2' x",
    "A='1 2' mysql hunter2",
    "ssh hunter2@host",
  ])("never shows an argument of %s", (command) => {
    expect(programOf(command)).not.toContain("hunter2");
  });
});

describe("runningPrograms", () => {
  let alive = true;
  let hidden = false;
  const pane = { hidden: () => hidden, alive: async () => alive };
  const shown = () => {
    flush();
    return [...runningPrograms()];
  };
  beforeEach(() => {
    alive = true;
    hidden = false;
    vi.useFakeTimers();
  });
  afterEach(() => {
    commandEnded(1);
    vi.useRealTimers();
  });

  it("shows what still runs after a while, and only if it has a process", async () => {
    commandStarted(1, "pnpm dev", pane);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(2900);
    expect(shown()).toEqual([]);
    await vi.advanceTimersByTimeAsync(200);
    expect(shown()).toEqual([[1, "pnpm"]]);
    commandEnded(1);
    expect(shown()).toEqual([]);
    alive = false;
    commandStarted(1, "pnpm dev", pane);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(4000);
    expect(shown()).toEqual([]);
  });

  it("notices the end of a program in a tab out of sight, then stops looking", async () => {
    commandStarted(1, "pnpm dev", pane);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(3100);
    hidden = true;
    alive = false;
    await vi.advanceTimersByTimeAsync(5000);
    expect(shown()).toEqual([]);
    expect(vi.getTimerCount()).toBe(0);
  });
});
