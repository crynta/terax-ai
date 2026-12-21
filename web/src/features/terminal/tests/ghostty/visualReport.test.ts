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

function report(name: string, data: object) {
  writeFileSync(join(dir, `${name}.check.json`), JSON.stringify(data));
}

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

it("requires two complete frames before comparing RGB values", () => {
  for (const [name, bytes] of [
    ["first", 4],
    ["second", 4],
    ["partial", 3],
    ["absent", 0],
  ] as const) {
    writeFileSync(
      join(dir, `${name}.json`),
      JSON.stringify({ width: 1, height: 1 }),
    );
    writeFileSync(join(dir, `${name}.rgba`), new Uint8Array(bytes));
  }
  expect(compare("parity", "first", "second").status).toBe(0);
  expect(compare("parity", "first", "absent").status).toBe(1);
  expect(compare("parity", "partial", "second").status).toBe(1);
});

it("compares split panes with the reference at its measured origin", () => {
  function grid(name: string, pixels: number[], origins: number[]) {
    const panes = origins.map((x) => {
      const box = { x, y: 0, width: 1, height: 1 };
      return { viewport: box, host: box, cols: 1, rows: 1 };
    });
    const meta = {
      width: pixels.length,
      height: 1,
      cell: { width: 1, height: 1 },
      clear: [0, 0, 0],
      dividers: [],
      panes,
    };
    writeFileSync(join(dir, `${name}.json`), JSON.stringify(meta));
    writeFileSync(
      join(dir, `${name}.rgba`),
      Uint8Array.from(pixels.flatMap((r) => [r, 0, 0, 255])),
    );
  }
  grid("one", [0, 255], [1]);
  grid("split", [255, 255], [0, 1]);
  grid("blank", [0, 0], [0, 1]);
  grid("twice", [255, 0], [0, 0]);
  grid("none", [0, 0], []);
  grid("outside", [255, 255], [0, 2]);
  expect(compare("grid", "split", "one").status).toBe(0);
  for (const name of ["blank", "none", "twice", "outside"]) {
    expect(compare("grid", name, "one").status, name).toBe(1);
  }
});
