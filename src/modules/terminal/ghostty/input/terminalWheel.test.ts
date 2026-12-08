import { describe, expect, it } from "vitest";
import {
  clampScrollSpeed,
  cursorKeySequence,
  DEFAULT_SCROLL_SPEED,
  encodeMouseReport,
  MAX_WHEEL_REPORTS_PER_EVENT,
  MAX_SCROLL_SPEED,
  MIN_SCROLL_SPEED,
  programWheelInput,
  programWheelRoute,
  LINES_PER_WHEEL_REPORT,
  WheelAccumulator,
  wheelLines,
  wheelRoute,
  wheelUnits,
} from "./terminalWheel";

describe("wheelLines", () => {
  it.each([
    [40, 0, 20, 24, 1, 2],
    [-30, 0, 20, 24, 1, -1.5],
    [3, 1, 20, 24, 1, 3],
    [-1, 2, 20, 24, 1, -24],
    [40, 0, 20, 24, 0.5, 1],
    [3, 1, 20, 24, 2, 6],
    [100, 0, 0, 24, 1, 100],
    [10, 0, 20, 24, 0, 0],
  ])(
    "%s px/lines in mode %s -> %s lines",
    (delta, mode, cell, rows, speed, lines) => {
      expect(wheelLines(delta, mode, cell, rows, speed)).toBeCloseTo(lines);
    },
  );

  it("treats non-finite input as no motion", () => {
    for (const delta of [Number.NaN, Infinity, -Infinity])
      expect(wheelLines(delta, 0, 20, 24, 1)).toBe(0);
    expect(wheelLines(10, 0, 20, 24, Number.NaN)).toBe(0);
  });
});

describe("wheelRoute", () => {
  const base = {
    mouseTracking: false,
    shiftKey: false,
    alternateScreen: false,
    alternateScroll: false,
  };

  it.each([
    [{}, "scrollback"],
    [{ mouseTracking: true }, "report"],
    [{ mouseTracking: true, shiftKey: true }, "scrollback"],
    [{ alternateScreen: true }, "scrollback"],
    [{ alternateScreen: true, alternateScroll: true }, "arrows"],
    [
      { alternateScreen: true, alternateScroll: true, mouseTracking: true },
      "report",
    ],
    [
      {
        alternateScreen: true,
        alternateScroll: true,
        mouseTracking: true,
        shiftKey: true,
      },
      "arrows",
    ],
    [{ alternateScroll: true }, "scrollback"],
  ] as const)("%j -> %s", (state, route) => {
    expect(wheelRoute({ ...base, ...state })).toBe(route);
  });
});

describe("WheelAccumulator", () => {
  it("emits whole lines and keeps the fraction", () => {
    const wheel = new WheelAccumulator();
    expect(wheel.push("report", 0.4)).toBe(0);
    expect(wheel.push("report", 0.4)).toBe(0);
    expect(wheel.push("report", 0.4)).toBe(1);
    expect(wheel.push("report", 2.3)).toBe(2);
    expect(wheel.push("report", 0.7)).toBe(1);
  });

  it("is exact over a long trackpad stream", () => {
    const wheel = new WheelAccumulator();
    let total = 0;
    for (let i = 0; i < 1000; i++) total += wheel.push("report", 0.05);
    expect(total).toBeGreaterThanOrEqual(49);
    expect(total).toBeLessThanOrEqual(50);
  });

  it("drops the fraction on reversal", () => {
    const wheel = new WheelAccumulator();
    wheel.push("report", 0.75);
    expect(wheel.push("report", -0.5)).toBe(0);
    expect(wheel.push("report", -0.5)).toBe(-1);
  });

  it("drops the fraction when the route changes", () => {
    const wheel = new WheelAccumulator();
    wheel.push("report", 0.75);
    expect(wheel.push("scrollback", 0.5)).toBe(0);
    expect(wheel.push("report", 0.5)).toBe(0);
  });

  it("caps a burst and never queues the excess", () => {
    const wheel = new WheelAccumulator();
    expect(wheel.push("arrows", 500, 10)).toBe(10);
    expect(wheel.push("arrows", -500, 10)).toBe(-10);
    expect(wheel.push("arrows", 0.5, 10)).toBe(0);
    expect(wheel.push("arrows", 0.5, 10)).toBe(1);
  });

  it("ignores non-finite and zero motion", () => {
    const wheel = new WheelAccumulator();
    wheel.push("report", 0.5);
    for (const lines of [0, Number.NaN, Infinity, -Infinity])
      expect(wheel.push("report", lines)).toBe(0);
    expect(wheel.push("report", 0.5)).toBe(1);
  });

  it("forgets everything on reset", () => {
    const wheel = new WheelAccumulator();
    wheel.push("report", 0.75);
    wheel.reset();
    expect(wheel.push("report", 0.5)).toBe(0);
  });
});

describe("cursorKeySequence", () => {
  it.each([
    ["up", false, "\x1b[A"],
    ["down", false, "\x1b[B"],
    ["up", true, "\x1bOA"],
    ["down", true, "\x1bOB"],
  ] as const)(
    "%s (application cursor keys: %s)",
    (direction, application, sequence) => {
      expect(cursorKeySequence(direction, application)).toBe(sequence);
    },
  );
});

describe("clampScrollSpeed", () => {
  it.each([
    [1, 1],
    [0.25, 0.25],
    [2.345, 2.35],
    [0, MIN_SCROLL_SPEED],
    [-3, MIN_SCROLL_SPEED],
    [1000, MAX_SCROLL_SPEED],
    [Number.NaN, DEFAULT_SCROLL_SPEED],
    [Infinity, DEFAULT_SCROLL_SPEED],
    ["2", DEFAULT_SCROLL_SPEED],
    [null, DEFAULT_SCROLL_SPEED],
    [undefined, DEFAULT_SCROLL_SPEED],
  ])("%s -> %s", (value, expected) => {
    expect(clampScrollSpeed(value)).toBe(expected);
  });
});

describe("wheelUnits", () => {
  it("is one report per three lines of motion and one key or row per line", () => {
    expect(LINES_PER_WHEEL_REPORT).toBe(3);
    expect(wheelUnits("report", 6)).toBe(2);
    expect(wheelUnits("report", -1.5)).toBe(-0.5);
    expect(wheelUnits("arrows", 6)).toBe(6);
    expect(wheelUnits("scrollback", -2.5)).toBe(-2.5);
  });
});

function program(
  modes: Partial<{ mouseTracking: boolean; alternateScreen: boolean }>,
  on: number[] = [],
) {
  return {
    cols: 80,
    rows: 24,
    modes: () => ({ mouseTracking: false, alternateScreen: false, ...modes }),
    mode: (mode: number) => on.includes(mode),
  };
}

const text = (bytes: Uint8Array | null) =>
  bytes === null ? null : new TextDecoder().decode(bytes);

describe("encodeMouseReport", () => {
  const at = { button: 64, modifiers: 0, col: 3, row: 4, release: false };

  it("writes SGR, X10 and UTF-8 forms", () => {
    expect(text(encodeMouseReport(at, { sgr: true, utf8: false }))).toBe(
      "\x1b[<64;3;4M",
    );
    expect(
      text(
        encodeMouseReport({ ...at, release: true }, { sgr: true, utf8: false }),
      ),
    ).toBe("\x1b[<64;3;4m");
    expect([...encodeMouseReport(at, { sgr: false, utf8: false })]).toEqual([
      27, 91, 77, 96, 35, 36,
    ]);
    expect([
      ...encodeMouseReport(
        { ...at, modifiers: 4, button: 4, release: true },
        { sgr: false, utf8: false },
      ),
    ]).toEqual([27, 91, 77, 39, 35, 36]);
    expect(
      [
        ...encodeMouseReport({ ...at, col: 900 }, { sgr: false, utf8: false }),
      ][4],
    ).toBe(255);
    expect(
      text(encodeMouseReport({ ...at, col: 300 }, { sgr: false, utf8: true })),
    ).toBe(`\x1b[M${String.fromCharCode(96, 332, 36)}`);
  });
});

describe("programWheelInput", () => {
  it("leaves the terminal's own scrollback to the viewer", () => {
    expect(programWheelRoute(program({}))).toBeNull();
    expect(programWheelRoute(program({ alternateScreen: true }))).toBeNull();
    expect(
      programWheelInput(program({ alternateScreen: true }), -3),
    ).toBeNull();
  });

  it("sends wheel notches to a program that tracks the mouse", () => {
    const tracking = program(
      { mouseTracking: true, alternateScreen: true },
      [1006],
    );
    expect(programWheelRoute(tracking)).toBe("report");
    expect(text(programWheelInput(tracking, -2))).toBe(
      "\x1b[<64;40;8M\x1b[<64;40;8M",
    );
    expect(text(programWheelInput(tracking, 1))).toBe("\x1b[<65;40;8M");
    expect(programWheelInput(tracking, 0)).toBeNull();
    expect(programWheelInput(tracking, Number.NaN)).toBeNull();
    expect(text(programWheelInput(tracking, -99))?.split("M").length).toBe(
      MAX_WHEEL_REPORTS_PER_EVENT + 1,
    );
  });

  it("sends cursor keys under alternate scroll, in the program's cursor key mode", () => {
    const arrows = program({ alternateScreen: true }, [1007]);
    expect(programWheelRoute(arrows)).toBe("arrows");
    expect(text(programWheelInput(arrows, -2))).toBe("\x1b[A\x1b[A");
    expect(
      text(programWheelInput(program({ alternateScreen: true }, [1007, 1]), 1)),
    ).toBe("\x1bOB");
  });
});
