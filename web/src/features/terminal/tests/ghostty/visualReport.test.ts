// @vitest-environment node

import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterAll, expect, it } from "vitest";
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

it("reports a broken sprite seam and a pixel mismatch independently", () => {
  const geometry = { cellWidth: 1, cellHeight: 1 };
  const rows = [[{ text: "──", fg: [255, 255, 255] as const }]];
  const rgba = new Uint8Array(8).fill(255);
  const frame = { width: 2, height: 1, rgba };
  function report(name: string, reference: boolean) {
    const seams = checkSeams(frame, rows, geometry);
    const expected = reference
      ? checkExpected(frame, rows, geometry, () => Uint8Array.of(255))
      : null;
    writeFileSync(
      join(dir, `${name}.check.json`),
      JSON.stringify({ seams, expected }),
    );
  }
  report("connected", false);
  rgba[0] = 241;
  report("pixel", true);
  rgba.fill(0, 4, 7);
  report("gap", false);
  expect(compare("check", "pixel").status).toBe(1);
  expect(compare("check", "gap").status).toBe(1);
  const result = compare("check", "gap", "pixel", "connected");
  expect(result.stdout).toContain("FAIL gap");
  expect(result.stdout).toContain("FAIL pixel");
  expect(result.stdout).toContain("PASS connected");
  expect(result.status).toBe(1);
});

function pane(x: number, width = 2, y = 0) {
  const viewport = { x, y, width, height: 1 };
  return { viewport, host: viewport, cols: 1, rows: 1 };
}

function grid(
  name: string,
  pixels: number[],
  panes: ReturnType<typeof pane>[],
  width = pixels.length,
) {
  const meta = {
    width,
    height: pixels.length / width,
    dpr: 1,
    cell: { width: 2, height: 1 },
    clear: [0, 0, 0],
    panes,
    dividers: panes.slice(1).map(({ host }) => ({ ...host, width: 0 })),
  };
  writeFileSync(join(dir, `${name}.json`), JSON.stringify(meta));
  writeFileSync(
    join(dir, `${name}.rgba`),
    Uint8Array.from(pixels.flatMap((red) => [red, 0, 0, 255])),
  );
}

it("reads the reference pane at its measured position on the canvas", () => {
  grid("offset", [0, 0, 0, 0, 255, 64], [pane(1, 2, 1)], 3);
  grid("split", [255, 64, 255, 64], [pane(0), pane(2)]);
  expect(compare("grid", "split", "offset").status).toBe(0);
});

it("compares the shared gutter when panes round to different widths", () => {
  const panes = [pane(0, 3), pane(3, 3)];
  grid("wide", [255, 64, 0, 0], [pane(0, 4)]);
  grid("narrow", [255, 64, 0, 255, 64, 0], panes);
  grid("bleed", [255, 64, 0, 255, 64, 83], panes);
  expect(compare("grid", "narrow", "wide").status).toBe(0);
  expect(compare("grid", "bleed", "wide").status).toBe(1);
});

it("rejects a solid grid even with a different colour in its gutter", () => {
  grid("blank", [64, 64, 0], [pane(0, 3)]);
  grid("blanks", [64, 64, 0, 64, 64, 0], [pane(0, 3), pane(3, 3)]);
  const result = compare("grid", "blanks", "blank");
  expect(result.status).toBe(1);
  expect(result.stderr).toContain("No pattern in the reference grid");
});

it("checks the extra column when a split pane is wider than its reference", () => {
  const panes = [pane(0), pane(2, 3)];
  grid("exact", [255, 64], [pane(0)]);
  grid("extra", [255, 64, 255, 64, 0], panes);
  grid("stray", [255, 64, 255, 64, 83], panes);
  expect(compare("grid", "extra", "exact").status).toBe(0);
  expect(compare("grid", "stray", "exact").status).toBe(1);
});

it("requires a split and exactly one reference pane", () => {
  grid("none", [0, 0], []);
  grid("one", [255, 64], [pane(0)]);
  grid("single", [255, 64], [pane(0)]);
  grid("pair", [255, 64, 255, 64], [pane(0), pane(2)]);
  grid("other", [255, 64, 255, 64], [pane(0), pane(2)]);
  expect(compare("grid", "none", "one").status).toBe(1);
  expect(compare("grid", "single", "one").status).toBe(1);
  expect(compare("grid", "pair", "other").status).toBe(1);
});

it("requires non-overlapping viewports inside both captures", () => {
  const pixels = [255, 64, 255, 64];
  grid("ref", [255, 64], [pane(0)]);
  grid("two", pixels, [pane(0), pane(2)]);
  grid("clipped", pixels, [pane(0), pane(2, 3)]);
  grid("overlap", pixels, [pane(0), pane(2), pane(2)]);
  grid("outside", [255, 64], [pane(0, 3)]);
  expect(compare("grid", "overlap", "ref").status).toBe(1);
  expect(compare("grid", "clipped", "ref").status).toBe(1);
  expect(compare("grid", "two", "outside").status).toBe(1);
});

it("rejects empty reports while accepting a checked glyph", () => {
  writeFileSync(join(dir, "empty.check.json"), "{}");
  writeFileSync(
    join(dir, "glyph.check.json"),
    JSON.stringify({ ok: true, checked: 1, failures: [] }),
  );
  expect(compare("check", "glyph").status).toBe(0);
  expect(compare("check", "empty").status).toBe(1);
  expect(compare("check").status).not.toBe(0);
});

it("requires complete, distinct frames at a matching scale", () => {
  for (const [name, length, dpr] of [
    ["left", 4, 1],
    ["right", 4, 1],
    ["partial", 3, 1],
    ["zoom", 4, 2],
  ] as const) {
    writeFileSync(
      join(dir, `${name}.json`),
      JSON.stringify({ width: 1, height: 1, dpr }),
    );
    writeFileSync(join(dir, `${name}.rgba`), new Uint8Array(length));
  }
  expect(compare("parity", "left", "right").status).toBe(0);
  for (const bad of ["partial", "zoom", "left"])
    expect(compare("parity", "left", bad).status, bad).toBe(1);
});

it("requires a mask for a procedural glyph but skips ordinary text", () => {
  const text = "──A\u{1fb00}";
  const rows = [[{ text, fg: [255, 255, 255] as const }]];
  const geometry = { cellWidth: 1, cellHeight: 1 };
  const frame = { width: 4, height: 1, rgba: new Uint8Array(16).fill(255) };
  const seams = checkSeams(frame, rows, geometry);
  for (const available of [true, false]) {
    const expected = checkExpected(frame, rows, geometry, (point) =>
      point === 0x2500 || (available && point === 0x1fb00)
        ? Uint8Array.of(255)
        : null,
    );
    writeFileSync(
      join(dir, "symbols.check.json"),
      JSON.stringify({ seams, expected }),
    );
    expect(compare("check", "symbols").status).toBe(available ? 0 : 1);
  }
});

it("reserves parity for one pattern captured by both renderers", () => {
  function capture(name: string, renderer?: string, pattern?: string) {
    writeFileSync(
      join(dir, `${name}.json`),
      JSON.stringify({ width: 2, height: 1, dpr: 1, renderer, pattern }),
    );
    writeFileSync(
      join(dir, `${name}.rgba`),
      Uint8Array.of(0, 0, 0, 255, 1, 2, 3, 255),
    );
  }
  capture("gl", "webgl", "icons");
  capture("gpu", "webgpu", "icons");
  capture("other", "webgl", "icons");
  capture("different", "webgpu", "cursor");
  capture("legacy");
  capture("older");
  expect(compare("parity", "gl", "gpu").stdout).toContain("PARITY PASSED");
  for (const name of ["other", "different", "legacy"])
    expect(compare("parity", "gl", name).status, name).toBe(1);
  const old = compare("parity", "legacy", "older");
  expect(old.status).toBe(0);
  expect(old.stdout).toContain("PIXELS ONLY");
  expect(old.stdout).not.toContain("PARITY");
});
