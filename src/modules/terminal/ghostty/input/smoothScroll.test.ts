import { describe, expect, it } from "vitest";
import {
  type FrameScheduler,
  SmoothScroll,
  smoothStep,
} from "@/modules/terminal/ghostty/input/smoothScroll";

function frames() {
  let queued: ((now: number) => void) | null = null;
  let now = 0;
  const scheduler: FrameScheduler = {
    request: (callback) => {
      queued = callback;
      return 1;
    },
    cancel: () => {
      queued = null;
    },
  };
  const run = (count = 1000) => {
    for (let i = 0; i < count && queued; i++) {
      const callback = queued;
      queued = null;
      now += 1000 / 60;
      callback(now);
    }
  };
  return { scheduler, run, pending: () => queued !== null };
}

describe("smoothStep", () => {
  it("covers a share of the distance per frame, the same at any refresh rate", () => {
    const one60 = smoothStep(10, 1000 / 60);
    expect(one60).toBeCloseTo(3, 5);
    const two120 = smoothStep(10, 1000 / 120);
    const afterTwo = two120 + smoothStep(10 - two120, 1000 / 120);
    expect(afterTwo).toBeCloseTo(one60, 5);
  });

  it("finishes a small remainder at once", () => {
    expect(smoothStep(0.04, 16)).toBe(0.04);
    expect(smoothStep(0, 16)).toBe(0);
  });
});

describe("SmoothScroll", () => {
  it("glides a jump over several frames in whole lines and then stops", () => {
    const f = frames();
    const steps: number[] = [];
    const scroll = new SmoothScroll((lines) => {
      steps.push(lines);
      return true;
    }, f.scheduler);
    scroll.push(-6);
    f.run();
    expect(steps.reduce((a, b) => a + b, 0)).toBe(-6);
    expect(steps.length).toBeGreaterThan(2);
    expect(steps.every((n) => Number.isInteger(n))).toBe(true);
    expect(f.pending()).toBe(false);
    expect(scroll.active).toBe(false);
  });

  it("drops the rest at the end of history and when turning around", () => {
    const f = frames();
    const steps: number[] = [];
    let room = 2;
    const scroll = new SmoothScroll((lines) => {
      if (room <= 0) return false;
      room -= Math.abs(lines);
      steps.push(lines);
      return true;
    }, f.scheduler);
    scroll.push(-20);
    f.run();
    expect(f.pending()).toBe(false);

    const g = frames();
    const moved: number[] = [];
    const turn = new SmoothScroll((lines) => {
      moved.push(lines);
      return true;
    }, g.scheduler);
    turn.push(-10);
    g.run(1);
    turn.push(4);
    g.run();
    expect(moved[moved.length - 1]).toBeGreaterThan(0);
    expect(moved.filter((n) => n > 0).reduce((a, b) => a + b, 0)).toBe(4);
  });
});
