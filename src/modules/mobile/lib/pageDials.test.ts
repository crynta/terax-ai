import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Box = { x: number; y: number; w: number; h: number };
type Point = { x: number; y: number };
type Dials = {
  KINDS: string[];
  HEIGHT: Record<string, number>;
  stateOf(status: string): string;
  viewOf(st: string, exited: boolean): string;
  initialsOf(name: string): string;
  lt(secs: number): number;
  ft(secs: number): string;
  hmix(a: number[], b: number[], p: number): number[];
  tilesLayout(count: number): {
    k: number;
    cols: number;
    height: number;
    cells: Point[];
  };
  mosaicBands(n: number): number[];
  mosaicLayout(sizes: number[]): {
    sections: { head: Box; tiles: Box[] }[];
    bottom: number;
  };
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

  it("draws an idle agent as idle, or exited when it went away", () => {
    expect(dials.viewOf("idle", false)).toBe("idle");
    expect(dials.viewOf("idle", true)).toBe("exit");
    expect(dials.viewOf("needs", false)).toBe("needs");
    expect(dials.viewOf("work", true)).toBe("work");
  });

  it("offers the five pictures, none of the retired ones", () => {
    expect(Array.from(dials.KINDS)).toEqual([
      "tiles",
      "discs",
      "droplets",
      "atom",
      "mosaic",
    ]);
    // Tiles, discs, droplets and the mosaic grow to what they hold.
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

describe("turn time", () => {
  it("scales 30 s to two hours logarithmically and survives no time at all", () => {
    expect(dials.lt(0)).toBe(0);
    expect(dials.lt(-5)).toBe(0);
    expect(dials.lt(Number.NaN)).toBe(0);
    expect(dials.lt(30)).toBe(0);
    expect(dials.lt(7200)).toBe(1);
    expect(dials.lt(99999)).toBe(1);
    expect(dials.lt(600)).toBeGreaterThan(dials.lt(120));
  });

  it("prints times the way the concepts do", () => {
    expect(dials.ft(45)).toBe("45s");
    expect(dials.ft(754)).toBe("13m");
    expect(dials.ft(5400)).toBe("1h30");
    expect(dials.ft(3660)).toBe("1h01");
    expect(dials.ft(3 * 86400 + 4 * 3600 + 120)).toBe("3d4h");
  });

  it("gives agents their two-letter mark", () => {
    expect(dials.initialsOf("Claude")).toBe("CL");
    expect(dials.initialsOf("OpenCode")).toBe("OC");
    expect(dials.initialsOf("Antigravity")).toBe("AG");
    expect(dials.initialsOf("Gemini")).toBe("GE");
    expect(dials.initialsOf("Other agents")).toBe("OT");
    expect(dials.initialsOf("")).toBe("");
  });
});

describe("tiles", () => {
  it("keeps the concept's three columns of cards for up to nine agents", () => {
    const nine = dials.tilesLayout(9);
    expect(nine.k).toBe(1);
    expect(nine.height).toBe(300);
    expect(nine.cells[4]).toEqual({ x: 117, y: 104 });
    expect(dials.tilesLayout(1).height).toBe(108);
    expect(dials.tilesLayout(0).cells).toHaveLength(0);
  });

  it("shrinks cards for a crowd and never lets them overlap or leave the canvas", () => {
    for (const count of [1, 4, 9, 10, 16, 17, 26, 40]) {
      const layout = dials.tilesLayout(count);
      expect(layout.cells).toHaveLength(count);
      const cards = layout.cells.map((cell) => ({
        x: cell.x + 3 * layout.k,
        y: cell.y + 3 * layout.k,
        w: 100 * layout.k,
        h: 88 * layout.k,
      }));
      for (const card of cards) {
        expect(inside(card, { x: 0, y: 0, w: 340, h: layout.height })).toBe(
          true,
        );
      }
      expectApart(cards);
    }
    expect(dials.tilesLayout(26).k).toBeLessThan(1);
  });
});

describe("mosaic", () => {
  const area = (r: Box) => r.w * r.h;

  it("splits a project's agents into even bands of at most four, six or eight", () => {
    expect(dials.mosaicBands(0)).toEqual([]);
    expect(dials.mosaicBands(3)).toEqual([3]);
    expect(dials.mosaicBands(5)).toEqual([3, 2]);
    expect(dials.mosaicBands(8)).toEqual([4, 4]);
    expect(dials.mosaicBands(9)).toEqual([5, 4]);
    expect(dials.mosaicBands(26)).toEqual([7, 7, 6, 6]);
    for (let n = 1; n <= 40; n += 1) {
      const bands = dials.mosaicBands(n);
      expect(bands.reduce((a, b) => a + b, 0)).toBe(n);
      expect(Math.max(...bands) - Math.min(...bands)).toBeLessThanOrEqual(1);
      expect(Math.max(...bands)).toBeLessThanOrEqual(8);
    }
  });

  it("puts the biggest tile first, whatever the agents' times", () => {
    const { tiles } = dials.mosaicLayout([4]).sections[0];
    for (const tile of tiles.slice(1)) {
      expect(area(tiles[0])).toBeGreaterThan(area(tile));
    }
  });

  it("fills every band edge to edge with no holes, tiles apart and readable", () => {
    for (const sizes of SHAPES) {
      const layout = dials.mosaicLayout(sizes);
      expect(layout.sections.map((section) => section.tiles.length)).toEqual(
        sizes,
      );
      const all = layout.sections.flatMap((section) => section.tiles);
      expectApart(all);
      for (const tile of all) {
        expect(tile.x).toBeGreaterThanOrEqual(12 - EPS);
        expect(tile.x + tile.w).toBeLessThanOrEqual(328 + EPS);
        expect(tile.w).toBeGreaterThan(70);
        expect(tile.h).toBeGreaterThanOrEqual(46 - EPS);
      }
      layout.sections.forEach((section) => {
        // The tiles cover their rows: their grid cells add up to four per row.
        const top = Math.min(...section.tiles.map((t) => t.y));
        const bottom = Math.max(...section.tiles.map((t) => t.y + t.h));
        expect(top).toBeCloseTo(section.head.y + section.head.h, 6);
        const rows = Math.round((bottom - top + 4) / 50);
        const cell = (316 - 12) / 4;
        const cells = section.tiles.reduce(
          (sum, t) =>
            sum +
            Math.round((t.w + 4) / (cell + 4)) * Math.round((t.h + 4) / 50),
          0,
        );
        expect(cells).toBe(rows * 4);
      });
      expect(layout.bottom).toBeCloseTo(
        Math.max(...all.map((t) => t.y + t.h)),
        6,
      );
    }
    expect(dials.mosaicLayout([]).sections).toHaveLength(0);
  });
});

describe("flip discs", () => {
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
