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
  const result = compare("check", "gap", "pixel", "connected");
  expect(result.stdout).toContain("FAIL gap");
  expect(result.stdout).toContain("FAIL pixel");
  expect(result.stdout).toContain("PASS connected");
  expect(result.status).toBe(1);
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
