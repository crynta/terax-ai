// @vitest-environment node

import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { URL as FileURL } from "node:url";
import { ghosttyWasmPath } from "@/features/terminal/tests/ghosttyWasmPath";
import {
  decodeGpuCell,
  GPU_CELL_BYTES,
  TeraxGhostty,
} from "@terax/ghostty-core/adapted";
import { beforeAll, describe, expect, it, onTestFinished } from "vitest";
import {
  COLS,
  packTicks,
  ROWS,
  SCROLLBACK_BYTES,
  SCROLLBACK_LINES,
  workload,
} from "../../../../../../scripts/vt-spike/workloads.mjs";
import { decodeFrames } from "../../lib/ptyWire";
import { AdaptedGhosttyTerminalModel } from "../AdaptedGhosttyTerminalModel";
import { NativeTerminalModel } from "../core/NativeTerminalModel";
import { NativeFrameReceiver } from "../core/nativeFrame";
import type {
  GhosttyGpuFrame,
  GhosttyTerminalModelApi,
} from "../GhosttyTerminalModel";

const native = process.env.TERAX_VT_SPIKE_BIN;
const artifacts = ["ghostty-vt.wasm", "ghostty-vt-scalar.wasm"];
type Tick = string | Uint8Array;
type Fixture = readonly [
  name: string,
  ticks: readonly Tick[],
  options?: {
    cols: number;
    rows: number;
    scrollbackLimit?: number;
    copy?: string;
  },
];

const styled = "e\u0301界\u{1f642}";
const stream = Buffer.from(`\x1b[1;3;4;38;2;1;2;3m${styled}\x1b[0m\x1b[6n`);
const small = { cols: 6, rows: 3 };
const splits = [1, 3, 7, stream.length].map(
  (size) =>
    [
      `UTF-8 and CSI in ${size}-byte writes`,
      Array.from({ length: Math.ceil(stream.length / size) }, (_, i) =>
        stream.subarray(i * size, (i + 1) * size),
      ),
      { ...small, copy: styled },
    ] as const,
);
const alternate = [
  "base",
  "\x1b[?10",
  "49h\x1b[Halt",
  "\ralt",
  "\ralt",
  "\x1b[?104",
  "9l",
];
const wrapped = ["abcde", "界e\u0301"];
const wrapSelection = {
  anchor: { line: 0, column: 0 },
  focus: { line: 0, column: small.cols - 1 },
  rectangular: false,
};
const bounded = [
  "0\r\n1\r\n2\r\n3\r\n4",
  "\r\n5",
  `\r\n${"x\r\n".repeat(512)}a\r\nb\r\nc`,
  "\x1b[3J",
];
const editors = ["vim", "nvim"].map(
  (name) =>
    [
      name,
      [
        "shell$ ",
        ...["start", "exit"].map((phase) =>
          readFileSync(
            new FileURL(
              `../../../../../../src-tauri/crates/terax-vt/src/tests/fixtures/${name}-${phase}.vt`,
              import.meta.url,
            ),
          ),
        ),
      ],
      { cols: 40, rows: 8 },
    ] as const,
);
const fixtures: Fixture[] = [
  ...editors,
  ...splits,
  [
    "alternate screen and identical redraws",
    alternate,
    { ...small, copy: "base" },
  ],
  [
    "wide character at the wrap boundary",
    wrapped,
    { ...small, copy: wrapped.join("") },
  ],
  [
    "scrollback page eviction and erase",
    bounded,
    { cols: 120, rows: 3, scrollbackLimit: 2, copy: "a\nb\nc" },
  ],
  [
    "tmux DCS passthrough",
    ["shell$ ", "\x1bPtmux;\x1b\x1b]11;?\x07\x1b\\", "after"],
  ],
  [
    "glyph epoch rollover",
    Array.from({ length: 10 }, (_, batch) => {
      const glyphs = Array.from({ length: 1800 }, (_, index) =>
        String.fromCodePoint(0x4e00 + batch * 1800 + index),
      ).join("");
      return `\x1b[H${glyphs}`;
    }),
  ],
  [
    "terminal controls and trim",
    [
      "shell$ ",
      "\x1b]2;embedded title\x07\x00x\u009by",
      `\r\n${"log\r\n".repeat(220)}`,
      "\x1b[3J",
    ],
  ],
  [
    "editor alternate screen",
    [
      "primary",
      "\x1b[?1049h\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[>3u\x1b[Heditor",
      "\x1b[3;5H\x1b[6n",
      "\x1b[<u\x1b[?1006l\x1b[?1002l\x1b[?1l\x1b[?1049l",
    ],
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
];

describe.each(artifacts)("%s", compareWith);

function compareWith(artifact: string) {
  let ghostty: TeraxGhostty;
  beforeAll(async () => {
    const bytes = await readFile(ghosttyWasmPath(artifact));
    ghostty = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
  });

  function adapted(cols = small.cols, scrollbackLimit = SCROLLBACK_LINES) {
    const model = new AdaptedGhosttyTerminalModel(ghostty, {
      backend: "ghostty-webgpu",
      cols,
      rows: small.rows,
      config: { scrollbackLimit },
    });
    onTestFinished(() => model.dispose());
    return model;
  }

  it.each(splits)(
    "%s preserves text, style and the cursor reply",
    (_, ticks) => {
      const replies: Buffer[] = [];
      const model = adapted();
      model.setReplySink((bytes) => replies.push(Buffer.from(bytes)));
      for (const tick of ticks) model.write(tick);
      const frame = model.consumeGpuFrame();
      const cells = gpuCells(frame, 0, 5);
      expect(cells.map((cell) => cell.wideLead)).toEqual([
        false,
        true,
        false,
        true,
        false,
      ]);
      expect(cells.map((cell) => cell.glyphId)).toEqual([1, 2, 0, 3, 0]);
      expect(cells[0]).toMatchObject({
        foreground: [1, 2, 3, 255],
        underlineStyle: 1,
      });
      expect(frame.newGlyphs.map(({ text, style }) => [text, style])).toEqual([
        ["e\u0301", 3],
        ["界", 3],
        ["\u{1f642}", 3],
      ]);
      expect(model.cursor()).toMatchObject({ x: 5, y: 0 });
      expect(Buffer.concat(replies).toString()).toBe("\x1b[1;6R");
      expect(copyToCursor(model)).toBe(styled);
    },
  );

  it("only damages changed rows on alternate-screen redraw and restores the primary", () => {
    const model = adapted();
    for (const [i, tick] of alternate.entries()) {
      model.write(Buffer.from(tick));
      const frame = model.consumeGpuFrame();
      const active = i >= 2 && i < 6;
      expect(model.modes().alternateScreen).toBe(active);
      expect(copyToCursor(model)).toBe(active ? "alt" : "base");
      if (i === 3 || i === 4) {
        expect(frame.dirtyRanges).toEqual([]);
        expect(frame.newGlyphs).toEqual([]);
      }
    }
  });

  it("copies the wrapped glyph when a selection ends on the blank spacer", () => {
    const model = adapted();
    const rowBytes = small.cols * GPU_CELL_BYTES;
    model.write(Buffer.from(wrapped[0]));
    const firstRow = model.consumeGpuFrame().cells.slice(0, rowBytes);
    model.write(Buffer.from(wrapped[1]));
    const frame = model.consumeGpuFrame();
    expect(frame.dirtyRanges).toEqual([{ start: 1, end: 1 }]);
    expect(frame.cells.subarray(0, rowBytes)).toEqual(firstRow);
    expect(gpuCells(frame, small.cols - 1, 1)[0].glyphId).toBe(0);
    expect(Array.from(model.linkSource().rowWrapped, Boolean)).toEqual([
      false,
      true,
      false,
    ]);
    model.setSelection(wrapSelection);
    expect(model.selectionText(wrapSelection)).toBe("abcde界");
  });

  it("reflows a wide wrap without copying the padding", () => {
    const model = adapted();
    for (const tick of wrapped) model.write(Buffer.from(tick));
    const glyphs = new Map<number, string>();
    let epoch = 0;
    for (const cols of [6, 12, 6]) {
      model.resize(cols, 3);
      const frame = model.consumeGpuFrame();
      expect(frame).toMatchObject({ cols, rows: 3, fullDamage: true });
      if (frame.epoch !== epoch) glyphs.clear();
      epoch = frame.epoch;
      for (const { id, text } of frame.newGlyphs) glyphs.set(id, text);
      const [lead, tail, combined] = gpuCells(frame, cols === 6 ? cols : 5, 3);
      expect(lead.wideLead).toBe(true);
      expect(glyphs.get(lead.glyphId)).toBe("界");
      expect(tail).toMatchObject({ glyphId: 0, wideLead: false });
      expect(glyphs.get(combined.glyphId)).toBe("e\u0301");
      expect(Boolean(model.linkSource().rowWrapped[1])).toBe(cols === 6);
      expect(model.cursor()).toMatchObject(
        cols === 6 ? { x: 3, y: 1 } : { x: 8, y: 0 },
      );
      expect(copyToCursor(model)).toBe(wrapped.join(""));
    }
  });

  it("clamps scrollback and retains the live rows through eviction and erase", () => {
    const model = adapted(120, 2);
    const visibleDigits = () => {
      const cells = model.renderCells();
      return String.fromCodePoint(
        ...[0, 1, 2].map((row) => cells.codepoint(row * model.cols)),
      );
    };
    model.write(Buffer.from(bounded[0]));
    model.scrollTo(999);
    expect(model.scrollPosition()).toEqual({ offset: 2, history: 2 });
    expect(visibleDigits()).toBe("012");
    model.scrollToBottom();
    expect(model.scrollPosition()).toEqual({ offset: 0, history: 2 });
    expect(visibleDigits()).toBe("234");
    for (const tick of bounded.slice(1, 3)) model.write(Buffer.from(tick));
    const { history } = model.scrollPosition();
    expect(history).toBeGreaterThan(0);
    expect(history).toBeLessThan(512);
    expect(model.readText(3)).toBe("a\nb\nc");
    model.write(Buffer.from(bounded[3]));
    expect(model.scrollPosition()).toEqual({ offset: 0, history: 0 });
    expect(copyToCursor(model)).toBe("a\nb\nc");
  });

  const compare = it.skipIf(!native).for(fixtures);
  compare("native VT matches %s", (fixture, { task }) => {
    const [name, ticks, grid] = fixture;
    const {
      cols = COLS,
      rows = ROWS,
      scrollbackLimit = SCROLLBACK_LINES,
    } = grid ?? {};
    if (!native) throw new Error("Set TERAX_VT_SPIKE_BIN to the built example");
    const run = spawnSync(
      native,
      ["wire", 1, cols, rows, scrollbackLimit, SCROLLBACK_BYTES, 0].map(String),
      { input: packTicks([...ticks]), maxBuffer: 16 * 1024 * 1024 },
    );
    if (run.error) throw run.error;
    expect(run.status, run.stderr.toString()).toBe(0);
    const options = {
      backend: "ghostty-webgpu",
      cols,
      rows,
      config: { scrollbackLimit },
    } as const;
    const reference = new AdaptedGhosttyTerminalModel(ghostty, options);
    const model = new NativeTerminalModel(
      options,
      () => true,
      async () => null,
      () => true,
      () => {},
    );
    let checkpoint = 0;
    const epochs = new Set<number>();
    let consumed = 0;
    const receiver = new NativeFrameReceiver((frame) => {
      const tick = ticks[checkpoint];
      if (tick === undefined) throw new Error("Unexpected extra frame");
      consumed += frame.bytes.length;
      model.apply(frame);
      reference.write(
        typeof tick === "string" ? new TextEncoder().encode(tick) : tick,
      );
      const expected = reference.consumeGpuFrame();
      const actual = model.consumeGpuFrame();
      compareCells(expected, actual.cells);
      if (ticks === wrapped && checkpoint === 1) {
        // Native also sends row 0 for the spacer flag used when copying.
        expect(actual.dirtyRanges).toEqual([{ start: 0, end: 1 }]);
        expect(expected.dirtyRanges).toEqual([{ start: 1, end: 1 }]);
        expect(model.selectionText(wrapSelection)).toBe("abcde界");
      } else {
        expect(actual.dirtyRanges).toEqual(expected.dirtyRanges);
      }
      expect(actual.newGlyphs).toEqual(expected.newGlyphs);
      expect([
        actual.rows,
        actual.cols,
        actual.epoch,
        actual.glyphCount,
        actual.fullDamage,
        actual.blinkingCells,
      ]).toEqual([
        expected.rows,
        expected.cols,
        expected.epoch,
        expected.glyphCount,
        expected.fullDamage,
        expected.blinkingCells,
      ]);
      expect(model.cursor()).toMatchObject(reference.cursor());
      const links = model.linkSource(),
        refLinks = reference.linkSource();
      expect(Array.from(links.rowWrapped, Boolean)).toEqual(
        Array.from(refLinks.rowWrapped, Boolean),
      );
      for (let i = 0; i < links.cellCount; i++) {
        if (links.linkIds[i] || refLinks.linkIds[i])
          expect(links.hyperlinkAt(i)).toBe(refLinks.hyperlinkAt(i));
      }
      if (grid?.copy !== undefined && checkpoint === ticks.length - 1) {
        expect(copyToCursor(model)).toBe(grid.copy);
        expect(copyToCursor(reference)).toBe(grid.copy);
      }
      epochs.add(actual.epoch);
      checkpoint++;
    });
    let offset = 0;
    try {
      for (let pos = 0; pos < run.stdout.length; ) {
        const length = run.stdout.readUInt32LE(pos);
        pos += 4;
        if (!length || length > run.stdout.length - pos)
          throw new Error("Invalid PTY response length");
        const envelope = decodeFrames(run.stdout.subarray(pos, pos + length));
        pos += length;
        for (const part of envelope) {
          if (part.kind !== "native" || part.id !== 1)
            throw new Error("Expected a native PTY frame");
          expect(part.offset).toBe(offset);
          offset += part.bytes.length;
          receiver.receive(part.bytes);
        }
      }
      if (checkpoint !== ticks.length)
        throw new Error(
          `Received ${checkpoint} of ${ticks.length} native frames`,
        );
      expect(consumed, "trailing partial frame").toBe(offset);
      if (name === "glyph epoch rollover") expect(epochs.size).toBe(2);
    } catch (cause) {
      throw new Error(frameContext(name, ticks, checkpoint), { cause });
    } finally {
      reference.dispose();
      model.dispose();
    }
    Object.assign(task.meta, {
      nativeVT: { artifact, name, total: fixtures.length },
    });
  });
}

function gpuCells({ cells }: GhosttyGpuFrame, start: number, count: number) {
  const words = new Uint32Array(
    cells.buffer,
    cells.byteOffset,
    cells.byteLength / 4,
  );
  return Array.from({ length: count }, (_, i) =>
    decodeGpuCell(words, start + i),
  );
}

function copyToCursor(model: GhosttyTerminalModelApi) {
  const { x, y } = model.cursor();
  return model.selectionText({
    anchor: { line: 0, column: 0 },
    focus: { line: y, column: x - 1 },
    rectangular: false,
  });
}

function frameContext(name: string, ticks: readonly Tick[], index: number) {
  const label = `${name}, frame ${index + 1}`;
  if (index >= ticks.length) return `${label} after EOF`;
  const prefix = ticks.slice(0, index + 1);
  if (prefix.reduce((size, tick) => size + Buffer.byteLength(tick), 0) <= 96)
    return `${label}, input chunks (hex) ${prefix.map((tick) => Buffer.from(tick).toString("hex")).join("|")}`;
  const input = Buffer.from(ticks[index]);
  return `${label}, ${input.length} bytes starting with ${input.subarray(0, 32).toString("hex")}`;
}

function compareCells(
  expected: Pick<GhosttyGpuFrame, "cols" | "cells">,
  actual: Uint8Array,
) {
  const { cells, cols } = expected;
  expect(actual.byteLength).toBe(cells.byteLength);
  if (Buffer.compare(cells, actual) === 0) return;
  const byte = cells.findIndex((value, i) => value !== actual[i]);
  const cell = Math.floor(byte / GPU_CELL_BYTES);
  throw new Error(
    `row ${Math.floor(cell / cols)}, column ${cell % cols}, byte ${byte % GPU_CELL_BYTES}: expected ${cells[byte]}, got ${actual[byte]}`,
  );
}

it("rejects a wrong cell at its first differing byte", () => {
  const cells = new Uint8Array(4 * GPU_CELL_BYTES);
  const wrong = cells.slice();
  wrong[3 * GPU_CELL_BYTES + 4] = 9;
  expect(() => compareCells({ cells, cols: 2 }, wrong)).toThrow(
    "row 1, column 1, byte 4: expected 0, got 9",
  );
});
