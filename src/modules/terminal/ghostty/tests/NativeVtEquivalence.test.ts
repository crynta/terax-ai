import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { TeraxGhostty } from "@terax/ghostty-core/adapted";
import { beforeAll, describe, expect, it } from "vitest";
import {
  COLS,
  packTicks,
  ROWS,
  SCROLLBACK_BYTES,
  SCROLLBACK_LINES,
  workload,
} from "../../../../../scripts/vt-spike/workloads.mjs";
import { AdaptedGhosttyTerminalModel } from "../AdaptedGhosttyTerminalModel";

const native = process.env.TERAX_VT_SPIKE_BIN;
const fixtures = [
  [
    "glyph epoch rollover",
    Array.from({ length: 10 }, (_, batch) => {
      const glyphs = Array.from({ length: 1800 }, (_, index) =>
        String.fromCodePoint(0x4e00 + batch * 1800 + index),
      ).join("");
      return `\x1b[H${glyphs}`;
    }),
  ],
  ["streaming", workload("streaming", 3)],
  ["one-row", [...workload("one-row", 3), ""]],
  ["ink", workload("ink", 4)],
  ["one-line", [...workload("one-line", 2), ...workload("cat", 3)]],
  ["tui", [...workload("tui", 3), "\x1b[?1049l"]],
  [
    "attributes and grapheme clusters",
    [
      "\x1b[1;3mBold italic\x1b[0m 日本語 e\u0301 👨‍👩‍👧‍👦",
      "\r\n\x1b[38;2;90;10;200;48;2;12;24;36;2;7mDim inverse\x1b[0m",
      "\r\n\x1b[4:3;58;2;70;80;90;5;9;53mDecorated\x1b[0m",
      "\r\n\x1b]8;;https://example.com\x1b\\Link\x1b]8;;\x1b\\",
      "\r\n\x1b[8mConcealed\x1b[0m",
      `\r\n${"w".repeat(COLS + 1)}\x1b[6 q`,
      "",
    ],
  ],
] as const;

type NativeSnapshot = {
  cols: number;
  rows: number;
  glyphs: number[];
  words: number[];
  epoch: number;
  dirtyRows: number[];
  fullDamage: boolean;
  blinkingCells: number;
  cursor: number[];
  wrapped: boolean[];
  links: [number, string][];
};

describe.skipIf(!native)("native VT and shipped adapted WASM", () => {
  let ghostty: TeraxGhostty;
  beforeAll(async () => {
    const bytes = await readFile(
      new URL(
        "../../../../../packages/ghostty-core/adapted/ghostty-vt.wasm",
        import.meta.url,
      ),
    );
    ghostty = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
  });

  it.each(fixtures)("%s produces equivalent GPU frames", (name, ticks) => {
    if (!native) throw new Error("Set TERAX_VT_SPIKE_BIN to the built example");
    const snapshot = spawnSync(
      native,
      ["snapshot", 1, COLS, ROWS, SCROLLBACK_LINES, SCROLLBACK_BYTES, 0].map(
        String,
      ),
      {
        input: packTicks([...ticks]),
        encoding: "utf8",
        maxBuffer: 8 * 1024 * 1024,
      },
    );
    if (snapshot.error) throw snapshot.error;
    expect(snapshot.status, snapshot.stderr).toBe(0);
    const frames: NativeSnapshot[] = snapshot.stdout
      .trimEnd()
      .split("\n")
      .map((line) => JSON.parse(line));
    expect(frames).toHaveLength(ticks.length);

    const model = new AdaptedGhosttyTerminalModel(ghostty, {
      backend: "ghostty-webgpu",
      cols: COLS,
      rows: ROWS,
      config: { scrollbackLimit: SCROLLBACK_LINES },
    });
    const glyphs: number[] = [];
    const differences: string[] = [];
    let epoch: number | undefined;
    const epochs = new Set<number>();
    try {
      for (const [checkpoint, tick] of ticks.entries()) {
        model.write(new TextEncoder().encode(tick));
        const frame = model.consumeGpuFrame();
        const expected = frames[checkpoint];
        expect([frame.cols, frame.rows]).toEqual([
          expected.cols,
          expected.rows,
        ]);
        const bytes = frame.cells;
        const nativeBytes = Buffer.from(
          Uint32Array.from(expected.words).buffer,
        );
        if (!nativeBytes.equals(bytes)) {
          const first = nativeBytes.findIndex(
            (value, index) => value !== bytes[index],
          );
          const cell = Math.floor(first / 16);
          const nativeCell = nativeBytes.subarray(cell * 16, cell * 16 + 16);
          const wasmCell = Buffer.from(
            bytes.subarray(cell * 16, cell * 16 + 16),
          );
          differences.push(
            `checkpoint ${checkpoint}, row ${Math.floor(cell / COLS)}, col ${cell % COLS}: native ${nativeCell.toString("hex")}, WASM ${wasmCell.toString("hex")}`,
          );
        }

        epochs.add(frame.epoch);
        expect(frame.epoch).toBe(expected.epoch);
        if (frame.epoch !== epoch) glyphs.length = 0;
        epoch = frame.epoch;
        for (const glyph of frame.newGlyphs) {
          const codepoints = Array.from(
            glyph.text,
            (scalar) => scalar.codePointAt(0) ?? 0,
          );
          glyphs.push(glyph.id, glyph.style, codepoints.length, ...codepoints);
        }
        const glyphBytes = Buffer.from(Uint32Array.from(glyphs).buffer);
        const nativeGlyphBytes = Buffer.from(
          Uint32Array.from(expected.glyphs).buffer,
        );
        if (!nativeGlyphBytes.equals(glyphBytes)) {
          const first = nativeGlyphBytes.findIndex(
            (value, index) => value !== glyphBytes[index],
          );
          const word =
            first < 0
              ? Math.min(glyphs.length, expected.glyphs.length)
              : Math.floor(first / 4);
          differences.push(
            `checkpoint ${checkpoint}, glyph word ${word}: native ${expected.glyphs[word]}, WASM ${glyphs[word]} (lengths ${expected.glyphs.length}/${glyphs.length})`,
          );
        }

        const dirtyRows = frame.dirtyRanges.flatMap(({ start, end }) =>
          Array.from({ length: end - start + 1 }, (_, index) => start + index),
        );
        if (dirtyRows.join() !== expected.dirtyRows.join()) {
          differences.push(
            `checkpoint ${checkpoint}, dirty rows: native [${expected.dirtyRows}], WASM [${dirtyRows}]`,
          );
        }
        const cursor = model.cursor();
        const cursorFields = [
          cursor.x,
          cursor.y,
          Number(cursor.visible),
          Number(cursor.blinking),
          ["block", "bar", "underline"].indexOf(cursor.style),
        ];
        if (cursorFields.join() !== expected.cursor.join()) {
          differences.push(
            `checkpoint ${checkpoint}, cursor [x,y,visible,blink,style]: native [${expected.cursor}], WASM [${cursorFields}]`,
          );
        }
        const source = model.linkSource();
        const wrapped = Array.from(source.rowWrapped, Boolean);
        if (wrapped.join() !== expected.wrapped.join()) {
          differences.push(
            `checkpoint ${checkpoint}, wrapped row markers differ`,
          );
        }
        const links: [number, string][] = [];
        for (let index = 0; index < source.linkIds.length; index += 1) {
          if (!source.linkIds[index]) continue;
          const link = source.hyperlinkAt(index);
          if (link != null) links.push([index, link]);
        }
        if (JSON.stringify(links) !== JSON.stringify(expected.links)) {
          differences.push(
            `checkpoint ${checkpoint}, OSC 8 cell links: native ${JSON.stringify(expected.links)}, WASM ${JSON.stringify(links)}`,
          );
        }
        if (frame.blinkingCells !== expected.blinkingCells) {
          differences.push(
            `checkpoint ${checkpoint}, blinking cells: native ${expected.blinkingCells}, WASM ${frame.blinkingCells}`,
          );
        }
        if (frame.fullDamage !== expected.fullDamage) {
          differences.push(
            `checkpoint ${checkpoint}, full damage: native ${expected.fullDamage}, WASM ${frame.fullDamage}`,
          );
        }
      }
    } finally {
      model.dispose();
    }
    if (name === "glyph epoch rollover") expect(epochs.size).toBe(2);
    expect(differences).toEqual([]);
  });
});
