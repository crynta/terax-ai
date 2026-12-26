import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterAll, expect, it } from "vitest";
import { guardCaptureGeometry } from "../../../../../../scripts/terminal-visual/captureGeometry";
import {
  checkExpected,
  checkSeams,
} from "../../../../../../scripts/terminal-visual/spriteCheck";

const dir = mkdtempSync(join(tmpdir(), "terax-pixels-"));
const script = resolve(
  import.meta.dirname,
  "../../../../../../scripts/terminal-visual/compare.mjs",
);
afterAll(() => rmSync(dir, { recursive: true, force: true }));

function compare(command: string, ...names: string[]) {
  const result = spawnSync(process.execPath, [script, command, dir, ...names], {
    encoding: "utf8",
    timeout: 5000,
  });
  if (result.error) throw result.error;
  return result;
}

function report(name: string, data: object) {
  writeFileSync(join(dir, `${name}.check.json`), JSON.stringify(data));
}

it("rejects a changed grid, scale or viewport during WebGPU readback", () => {
  const grid = {
    cols: 80,
    rows: 24,
    viewport: { x: 0, y: 0, width: 640, height: 384 },
  };
  const metrics = { deviceCellWidth: 8, deviceCellHeight: 16 };
  const check = guardCaptureGeometry(grid, metrics, 1);
  expect(() => check({ ...grid }, { ...metrics }, 1)).not.toThrow();
  expect(() => check({ ...grid, cols: 81 }, metrics, 1)).toThrow();
  expect(() => check(grid, { ...metrics, deviceCellWidth: 9 }, 1)).toThrow();
  expect(() => check(grid, metrics, 2)).toThrow();
  grid.viewport.x += 1;
  expect(() => check(grid, metrics, 1)).toThrow();
});

it("checks actual sprite boundaries even without a procedural reference", () => {
  const geometry = { cellWidth: 1, cellHeight: 1 };
  const rows = [[{ text: "──" }]];
  const rgba = new Uint8Array(8).fill(255);
  const frame = { width: 2, height: 1, rgba };
  const capture = () => ({
    seams: checkSeams(frame, rows, geometry),
    expected: null,
  });

  report("connected", capture());
  expect(compare("check", "connected").status).toBe(0);
  rgba.fill(0, 4, 7);
  const broken = capture();
  expect(broken.seams.brokenBoundaries).toBe(1);
  report("gap", broken);
  const result = compare("check", "gap", "connected");
  expect(result.stdout).toContain("FAIL gap");
  expect(result.stdout).toContain("PASS connected");
  expect(result.status).toBe(1);
});

it("rejects a wrong pixel even when the seam is intact", () => {
  const geometry = { cellWidth: 1, cellHeight: 1 };
  const rows = [[{ text: "──", fg: [255, 255, 255] as const }]];
  const rgba = new Uint8Array(8).fill(255);
  const frame = { width: 2, height: 1, rgba };
  rgba[0] = 241;
  const seams = checkSeams(frame, rows, geometry);
  const expected = checkExpected(frame, rows, geometry, () =>
    Uint8Array.of(255),
  );
  expect(seams.brokenBoundaries).toBe(0);
  expect(expected.mismatched).toBe(1);
  report("pixel", { seams, expected });
  expect(compare("check", "pixel").status).toBe(1);
});

it("requires a nonempty check and preserves glyph failures", () => {
  report("glyph", { ok: true, checked: 1, failures: [] });
  report("missing", { ok: false, checked: 1, failures: ["missing glyph"] });
  report("empty", {});
  expect(compare("check", "glyph").status).toBe(0);
  expect(compare("check", "missing").status).toBe(1);
  expect(compare("check", "empty").status).toBe(1);
  expect(compare("check").status).not.toBe(0);
});

function frame(name: string, pixels: number[], meta: object) {
  writeFileSync(
    join(dir, `${name}.json`),
    JSON.stringify({ width: pixels.length, height: 1, dpr: 1, ...meta }),
  );
  writeFileSync(
    join(dir, `${name}.rgba`),
    Uint8Array.from(pixels.flatMap((r) => [r, 0, 0, 255])),
  );
}

it("requires two complete frames at the same scale before comparing RGB values", () => {
  frame("first", [100], {});
  frame("second", [101], {});
  frame("changed", [102], {});
  frame("zoom", [100], { dpr: 2 });
  frame("absent", [], { width: 1 });
  frame("partial", [100], {});
  writeFileSync(join(dir, "partial.rgba"), Uint8Array.of(100, 0, 0));
  const legacy = compare("parity", "first", "second");
  expect(legacy.status).toBe(0);
  expect(legacy.stdout).toContain("PIXELS ONLY");
  for (const bad of ["absent", "partial", "changed", "zoom", "first"]) {
    expect(compare("parity", "first", bad).status, bad).toBe(1);
  }
});

it("checks both renderer identity and pattern before declaring parity", () => {
  const gl = { renderer: "webgl", pattern: "icons" };
  const gpu = { renderer: "webgpu", pattern: "icons" };
  frame("gl", [100, 0], gl);
  frame("gl-copy", [100, 0], gl);
  frame("gpu", [100, 0], gpu);
  frame("cursor", [100, 0], { ...gpu, pattern: "cursor" });
  const result = compare("parity", "gl", "gpu");
  expect(result.status).toBe(0);
  expect(result.stdout).toContain("PARITY PASSED");
  expect(compare("parity", "gl", "gl-copy").status).toBe(1);
  expect(compare("parity", "gl", "cursor").status).toBe(1);
});

it("allows a solid colour only for an intentional empty pattern", () => {
  for (const pattern of ["empty", "icons"]) {
    frame("a", [32, 32], { renderer: "webgl", pattern });
    frame("b", [32, 32], { renderer: "webgpu", pattern });
    expect(compare("parity", "a", "b").status).toBe(
      pattern === "empty" ? 0 : 1,
    );
  }
});

function pane(x: number, width = 2, hostX = x) {
  const viewport = { x, y: 0, width, height: 1 };
  return { viewport, host: { ...viewport, x: hostX }, cols: 1, rows: 1 };
}

function grid(
  name: string,
  pixels: number[],
  panes: ReturnType<typeof pane>[],
  dividers = panes
    .slice(1)
    .map(({ host }) => ({ x: host.x, y: 0, width: 0, height: 1 })),
) {
  frame(name, pixels, {
    cell: { width: 2, height: 1 },
    clear: [0, 0, 0],
    dividers,
    panes,
  });
}

it("compares split panes with the reference at its measured origin", () => {
  const pair = [pane(0), pane(2)];
  const pixels = [255, 64, 255, 64];
  grid("one", [0, 255, 64], [pane(1)]);
  grid("split", pixels, pair);
  grid("blank", [0, 0, 0, 0], pair);
  grid("twice", [255, 64], [pane(0), pane(0)]);
  grid("none", [0, 0], []);
  grid("outside", pixels, [pane(0), pane(3)]);
  grid("undivided", pixels, pair, []);
  expect(compare("grid", "split", "one").status).toBe(0);
  for (const name of ["blank", "none", "twice", "outside", "undivided"]) {
    expect(compare("grid", name, "one").status, name).toBe(1);
  }
});

it("requires a pattern inside the grid even if the captures agree", () => {
  for (const color of [0, 32]) {
    grid("uniform", [color, color, 255], [pane(0, 3)]);
    grid("solid", Array(4).fill(color), [pane(0), pane(2)]);
    expect(compare("grid", "solid", "uniform").status, String(color)).toBe(1);
  }
});

it("checks the common gutter after rounding and the reference host", () => {
  grid("reference", [255, 64, 0, 0], [pane(0, 4)]);
  grid("shifted", [255, 64, 0, 0], [pane(0, 4, 1)]);
  grid("short", [255, 64, 0, 255, 64, 0], [pane(0, 3), pane(3, 3)]);
  grid("bleed", [255, 64, 0, 255, 64, 83], [pane(0, 3), pane(3, 3)]);
  expect(compare("grid", "short", "reference").status).toBe(0);
  expect(compare("grid", "bleed", "reference").status).toBe(1);
  expect(compare("grid", "short", "shifted").status).toBe(1);
});
