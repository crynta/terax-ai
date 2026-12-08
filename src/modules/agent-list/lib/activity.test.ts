import { describe, expect, it } from "vitest";
import {
  ACTIVE_TICKS,
  type ActivityTrack,
  NEW_TRACK,
  QUIET_TICKS,
  stepActivity,
} from "./activity";

function run(steps: readonly (readonly [number | null, boolean?])[]): {
  track: ActivityTrack;
  verdicts: (string | null)[];
} {
  let track = NEW_TRACK;
  const verdicts: (string | null)[] = [];
  for (const [revision, typed] of steps) {
    const next = stepActivity(track, revision, typed === true);
    track = next.track;
    verdicts.push(next.verdict);
  }
  return { track, verdicts };
}

describe("stepActivity", () => {
  it("calls sustained output work, not a single redraw", () => {
    expect(run([[1], [2], [2], [2]]).verdicts).toEqual([
      null,
      null,
      null,
      null,
    ]);
    const steady = run([[1], [2], [3], [4], [5]]).verdicts;
    expect(steady.indexOf("working")).toBe(ACTIVE_TICKS);
    expect(steady[4]).toBe("working");
  });

  it("calls a still screen stopped only after it stays still", () => {
    const steps = [[1], ...Array.from({ length: QUIET_TICKS }, () => [1])];
    const { verdicts } = run(steps as [number][]);
    expect(verdicts.slice(0, QUIET_TICKS)).toEqual(
      Array.from({ length: QUIET_TICKS }, () => null),
    );
    expect(verdicts[QUIET_TICKS]).toBe("quiet");
  });

  it("does not count ticks in which the user typed", () => {
    const { verdicts, track } = run([
      [1],
      [2, true],
      [3, true],
      [4, true],
      [5, true],
    ]);
    expect(verdicts).toEqual([null, null, null, null, null]);
    expect(track).toEqual({ revision: 5, active: 0, quiet: 0 });
  });

  it("one pause does not end a streak of quiet, one change does", () => {
    const { track } = run([[1], [1], [1], [2]]);
    expect(track).toMatchObject({ active: 1, quiet: 0 });
  });

  it("waits for a terminal that has no revision yet", () => {
    expect(run([[null], [null], [1], [2]]).verdicts).toEqual([
      null,
      null,
      null,
      null,
    ]);
  });
});
