import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Point = {
  x: number;
  y: number;
  r: number;
  ring: string;
  fixed: boolean;
  angle?: number;
  still?: boolean;
};
type Body = {
  status: string;
  base?: number | null;
  worked?: number;
  waitFrom?: number | null;
  restFrom?: number | null;
  exited?: boolean;
};
type Orbit = {
  radiusFor(minutes: number): number;
  ringRadii(rings: { key: string; minutes: number }[]): Map<string, number>;
  trailDegrees(minutes: number): number;
  slots(count: number, phase: number): number[];
  arrange(angles: number[], phase: number): { phase: number; slots: number[] };
  gapAngle(angles: number[], fallback: number): number;
  spread(points: Point[]): number[];
  separation(points: Point[]): number[];
  tagFor(body: Body, now: number): string;
  INNER: number;
  OUTER: number;
  GAP: number;
  SPACE: number;
};

// The phone page's own file, run as the browser runs it: a plain script on the global object.
function load(): Orbit {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/orbit.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxOrbit?: Orbit } = {};
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxOrbit) throw new Error("orbit.js did not load");
  return sandbox.TeraxOrbit;
}

const orbit = load();
const MIN = 60_000;

describe("distance from the sun", () => {
  it("grows with the turn's working time, fast at first and slower later", () => {
    expect(orbit.radiusFor(0)).toBe(orbit.INNER);
    const five = orbit.radiusFor(5) - orbit.INNER;
    const fifteen = orbit.radiusFor(15) - orbit.radiusFor(5);
    const hour = orbit.radiusFor(60) - orbit.radiusFor(15);
    expect(five).toBeGreaterThan(fifteen / 2);
    expect(hour).toBeLessThan(five + fifteen);
    expect(orbit.radiusFor(-3)).toBe(orbit.INNER);
  });

  it("keeps rings in the order of their times, apart, and inside the outer edge", () => {
    const radii = orbit.ringRadii([
      { key: "b", minutes: 40 },
      { key: "a", minutes: 1 },
      { key: "c", minutes: 1.5 },
    ]);
    const a = radii.get("a") ?? 0;
    const c = radii.get("c") ?? 0;
    const b = radii.get("b") ?? 0;
    expect(a).toBeLessThan(c);
    expect(c).toBeLessThan(b);
    expect(c - a).toBeGreaterThanOrEqual(orbit.GAP - 0.001);
    expect(b).toBeLessThanOrEqual(orbit.OUTER);
  });

  it("squeezes many long rings inside the edge without changing their order", () => {
    const radii = orbit.ringRadii(
      [5, 10, 20, 40, 80].map((minutes, index) => ({
        key: `p${index}`,
        minutes,
      })),
    );
    const values = [...radii.values()];
    expect(values[values.length - 1]).toBeCloseTo(orbit.OUTER, 5);
    expect(values).toEqual([...values].sort((x, y) => x - y));
  });

  it("puts a lone very long turn on the outer edge", () => {
    expect(orbit.ringRadii([{ key: "x", minutes: 600 }]).get("x")).toBe(
      orbit.OUTER,
    );
  });

  it("lengthens the trail with time, up to a limit", () => {
    expect(orbit.trailDegrees(1)).toBeLessThan(orbit.trailDegrees(10));
    expect(orbit.trailDegrees(10_000)).toBe(110);
  });
});

describe("places on a ring", () => {
  it("spreads agents evenly and turns them together", () => {
    expect(Array.from(orbit.slots(4, 10))).toEqual([10, 100, 190, 280]);
    expect(Array.from(orbit.slots(1, 0))).toEqual([0]);
  });

  const placesOf = (angles: number[], phase: number) => {
    const { phase: next, slots } = orbit.arrange(angles, phase);
    return slots.map((slot) => (next + (slot * 360) / angles.length) % 360);
  };
  const apart = (a: number, b: number) =>
    Math.abs(((((a - b) % 360) + 540) % 360) - 180);

  it("keeps a lone planet where it is instead of sending it to the ring's phase", () => {
    expect(placesOf([200], 10)[0]).toBeCloseTo(200, 6);
  });

  it("spreads planets that join with little movement and in their order round the ring", () => {
    // Two planets already opposite each other, a third resumes right behind the first.
    const angles = [10, 190, 30];
    const places = placesOf(angles, 10);
    for (const [index, angle] of angles.entries()) {
      expect(apart(places[index], angle)).toBeLessThan(60);
    }
    const sorted = [...places].sort((a, b) => a - b);
    expect(apart(sorted[0], sorted[1])).toBeCloseTo(120, 6);
    expect(apart(sorted[1], sorted[2])).toBeCloseTo(120, 6);
  });

  it("finds the widest gap for a planet that arrives", () => {
    expect(orbit.gapAngle([0, 90], 5)).toBe(225);
    expect(orbit.gapAngle([350, 20, 100], 5)).toBe(225);
    expect(orbit.gapAngle([], 42)).toBe(42);
  });
});

describe("making room", () => {
  const point = (
    x: number,
    r: number,
    ring: string,
    fixed: boolean,
  ): Point => ({ x, y: 0, r, ring, fixed });

  it("lifts a moving planet over one that stopped on the same ring", () => {
    const push = orbit.separation([
      point(0, 80, "a", true),
      point(10, 80, "a", false),
    ]);
    expect(push[0]).toBe(0);
    expect(push[1]).toBeGreaterThan(0);
  });

  it("lets neighbouring rings share the room, and never moves a stopped planet", () => {
    const shared = orbit.separation([
      point(0, 80, "a", false),
      point(20, 100, "b", false),
    ]);
    expect(shared[0]).toBeLessThan(0);
    expect(shared[1]).toBeGreaterThan(0);
    const one = orbit.separation([
      point(0, 80, "a", true),
      point(20, 100, "b", false),
    ]);
    expect(one[0]).toBe(0);
    expect(one[1]).toBeGreaterThan(shared[1]);
  });

  it("turns stopped planets on close rings apart along their rings", () => {
    const turns = orbit.spread([
      { ...point(0, 80, "a", true), angle: 0, still: true },
      { ...point(5, 94, "b", true), angle: 3, still: true },
      { ...point(5, 94, "c", false), angle: 3, still: false },
    ]);
    expect(turns[0]).toBeLessThan(0);
    expect(turns[1]).toBeGreaterThan(0);
    expect(turns[2]).toBe(0);
  });

  it("leaves planets alone when they are apart", () => {
    expect(
      Array.from(
        orbit.separation([
          point(0, 80, "a", false),
          point(orbit.SPACE + 1, 80, "a", false),
        ]),
      ),
    ).toEqual([0, 0]);
  });
});

describe("time tags", () => {
  const now = 100 * MIN;
  it("says how long the turn worked, how long a question waits, and how long a rest has lasted", () => {
    expect(orbit.tagFor({ status: "working", base: now - 12 * MIN }, now)).toBe(
      "12m",
    );
    expect(
      orbit.tagFor(
        { status: "needs", worked: 3 * MIN, waitFrom: now - 30_000 },
        now,
      ),
    ).toBe("asks 30s");
    expect(orbit.tagFor({ status: "done", worked: 75 * MIN }, now)).toBe(
      "done in 1h 15m",
    );
    expect(orbit.tagFor({ status: "belt", restFrom: now - 5 * MIN }, now)).toBe(
      "rested 5m ago",
    );
    expect(
      orbit.tagFor(
        { status: "belt", exited: true, restFrom: now - 2 * MIN },
        now,
      ),
    ).toBe("left 2m ago");
  });
});
