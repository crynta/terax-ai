import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Box = { x: number; y: number; w: number; h: number };
type Point = { x: number; y: number };
type Dials = {
  KINDS: string[];
  HEIGHT: Record<string, number>;
  stateOf(status: string): string;
  initialsOf(name: string): string;
  hmix(a: number[], b: number[], p: number): number[];
  discCards(sizes: number[]): {
    r: number;
    cards: Box[];
    pts: Point[][];
    bottom: number;
  };
  orbitPoint(st: string, th: number): [number, number];
};

// The phone page's own file, run as the browser runs it: a plain script on the global object.
function load(): Dials {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/dials.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxDials?: Dials } = {};
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxDials) throw new Error("dials.js did not load");
  return sandbox.TeraxDials;
}

const dials = load();
const EPS = 1e-6;
const SHAPES = [
  [1],
  [2],
  [3, 2, 2, 2],
  [1, 1, 1, 1, 1, 1],
  [12, 9, 5],
  [26],
  [5, 1, 7, 2, 3, 1, 4, 3],
];

const inside = (r: Box, box: Box) =>
  r.x >= box.x - EPS &&
  r.y >= box.y - EPS &&
  r.x + r.w <= box.x + box.w + EPS &&
  r.y + r.h <= box.y + box.h + EPS;

const apart = (a: Box, b: Box) =>
  a.x + a.w <= b.x + EPS ||
  b.x + b.w <= a.x + EPS ||
  a.y + a.h <= b.y + EPS ||
  b.y + b.h <= a.y + EPS;

function expectApart(rects: Box[]) {
  for (let i = 0; i < rects.length; i += 1) {
    for (let j = i + 1; j < rects.length; j += 1) {
      expect(apart(rects[i], rects[j])).toBe(true);
    }
  }
}

describe("dial states", () => {
  it("keeps checked, exited and closed agents out of done: they are idle", () => {
    expect(["needs", "working", "done", "belt"].map(dials.stateOf)).toEqual([
      "needs",
      "work",
      "done",
      "idle",
    ]);
  });

  it("offers the two pictures, none of the retired ones (Tiles, Flip discs, Mosaic)", () => {
    expect(Array.from(dials.KINDS)).toEqual(["droplets", "atom"]);
    // Droplets grow to what they hold.
    expect(Object.keys(dials.HEIGHT)).toEqual(["atom"]);
  });

  it("blends state colours without passing through a foreign hue", () => {
    const amber = [25, 95, 53];
    const blue = [217, 91, 60];
    expect(dials.hmix(amber, blue, 0)).toEqual(amber);
    expect(dials.hmix(amber, blue, 1)).toEqual(blue);
    const same = dials.hmix(blue, blue, 0.4);
    same.forEach((value, index) => {
      expect(value).toBeCloseTo(blue[index], 6);
    });
    expect(dials.hmix(amber, blue, 0.5)[1]).toBeLessThan(30);
  });
});

describe("agent marks", () => {
  it("gives agents their two-letter mark", () => {
    expect(dials.initialsOf("Claude")).toBe("CL");
    expect(dials.initialsOf("OpenCode")).toBe("OC");
    expect(dials.initialsOf("Antigravity")).toBe("AG");
    expect(dials.initialsOf("Gemini")).toBe("GE");
    expect(dials.initialsOf("Other agents")).toBe("OT");
    expect(dials.initialsOf("")).toBe("");
  });
});

describe("droplet cards", () => {
  const box = { x: 12, y: 12, w: 316, h: Number.POSITIVE_INFINITY };

  it("gives each project its own card holding its discs", () => {
    const layout = dials.discCards([2, 2, 4]);
    expect(layout.cards).toHaveLength(3);
    expect(layout.pts.map((list) => list.length)).toEqual([2, 2, 4]);
    layout.pts.forEach((list, index) => {
      const card = layout.cards[index];
      for (const p of list) {
        expect(p.x - layout.r).toBeGreaterThan(card.x);
        expect(p.x + layout.r).toBeLessThan(card.x + card.w);
        expect(p.y - layout.r).toBeGreaterThan(card.y + 30);
        expect(p.y + layout.r + 14).toBeLessThanOrEqual(card.y + card.h);
      }
    });
    // Small projects share a row and fill it; a bigger one starts the next.
    expect(layout.cards[0].y).toBe(layout.cards[1].y);
    const last = layout.cards[1];
    expect(last.x + last.w).toBeCloseTo(box.x + box.w, 6);
    expect(layout.cards[2].y).toBeGreaterThan(
      layout.cards[0].y + layout.cards[0].h,
    );
  });

  it("keeps cards inside the width, apart, and discs apart, for any shape", () => {
    for (const sizes of SHAPES) {
      const layout = dials.discCards(sizes);
      expect(layout.pts.map((list) => list.length)).toEqual(sizes);
      for (const card of layout.cards) expect(inside(card, box)).toBe(true);
      expectApart(layout.cards);
      const all = layout.pts.flat();
      for (let i = 0; i < all.length; i += 1) {
        for (let j = i + 1; j < all.length; j += 1) {
          expect(
            Math.hypot(all[i].x - all[j].x, all[i].y - all[j].y),
          ).toBeGreaterThan(2 * layout.r);
        }
      }
      expect(layout.bottom).toBeCloseTo(
        Math.max(...layout.cards.map((card) => card.y + card.h)),
        6,
      );
    }
  });

  it("shrinks the discs for a crowd, never below a tappable size", () => {
    expect(dials.discCards([2]).r).toBe(24);
    const crowd = dials.discCards([26, 12, 9]);
    expect(crowd.r).toBeLessThan(24);
    expect(crowd.r).toBeGreaterThanOrEqual(10);
  });
});

describe("atom", () => {
  it("puts each state's electrons on its own tilted orbit", () => {
    for (const st of ["needs", "work", "done"]) {
      for (const th of [0, 1, 2.5, 4]) {
        const [x, y] = dials.orbitPoint(st, th);
        expect(Math.hypot(x - 170, y - 182)).toBeLessThanOrEqual(112 + EPS);
        expect(Math.hypot(x - 170, y - 182)).toBeGreaterThanOrEqual(40 - EPS);
      }
    }
    // The needs orbit stands upright: its far ends are straight above and below the core.
    const [x, y] = dials.orbitPoint("needs", 0);
    expect(x).toBeCloseTo(170, 6);
    expect(y).toBeCloseTo(182 + 112, 6);
  });
});
