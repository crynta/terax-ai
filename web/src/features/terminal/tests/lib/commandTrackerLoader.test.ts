import {
  commandEnded,
  commandStarted,
} from "@/features/terminal/lib/commandTrackerLoader";
import {
  commandsEnded,
  runningPrograms,
} from "@/features/terminal/lib/runningPrograms";
import { flush } from "solid-js";
import { expect, it, vi } from "vitest";

it("discards ended and superseded commands while loading program labels", async () => {
  vi.useFakeTimers();
  const alive = vi.fn(async () => true);
  const pane = { hidden: () => false, alive };
  const before = commandsEnded();
  try {
    commandStarted(1, "old", pane);
    commandStarted(2, "short", pane);
    commandStarted(3, "replaced", pane);
    commandStarted(4, "keep", pane);
    commandStarted(1, "latest", pane);
    commandEnded(2);
    commandStarted(3, undefined, pane);
    flush();
    expect(commandsEnded()).toBe(before + 1);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(3100);
    flush();
    expect(alive).toHaveBeenCalledTimes(2);
    expect([...runningPrograms()]).toEqual([
      [1, "latest"],
      [4, "keep"],
    ]);
    commandEnded(1);
    commandEnded(4);
    flush();
    expect(runningPrograms().size).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});
