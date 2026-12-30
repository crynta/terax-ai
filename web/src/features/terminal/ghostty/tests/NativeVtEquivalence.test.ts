// @vitest-environment node
import { URL as FileURL } from "node:url";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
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
} from "../../../../../../scripts/vt-spike/workloads.mjs";
import { decodeFrames } from "../../lib/ptyWire";
import { NativeTerminalModel } from "../core/NativeTerminalModel";
import { NativeFrameReceiver } from "../core/nativeFrame";
import { AdaptedGhosttyTerminalModel } from "../AdaptedGhosttyTerminalModel";

const native = process.env.TERAX_VT_SPIKE_BIN;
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
    ] as const,
);
const wrapped = ["x".repeat(COLS - 1), "界"] as const;
const fixtures = [
  ...editors,
  ["selection ending on a wrap spacer", wrapped],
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
] as const;

describe.skipIf(!native).each(["ghostty-vt.wasm", "ghostty-vt-scalar.wasm"])(
  "native VT and %s",
  compareWith,
);

function compareWith(artifact: string) {
  let ghostty: TeraxGhostty;
  beforeAll(async () => {
    const bytes = await readFile(
      new FileURL(
        `../../../../../../packages/ghostty-core/adapted/${artifact}`,
        import.meta.url,
      ),
    );
    ghostty = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
  });

  it.each(fixtures)("%s produces equivalent GPU frames", (name, ticks) => {
    if (!native) throw new Error("Set TERAX_VT_SPIKE_BIN to the built example");
    const editor = name === "vim" || name === "nvim";
    const cols = editor ? 40 : COLS;
    const rows = editor ? 8 : ROWS;
    const run = spawnSync(
      native,
      ["wire", 1, cols, rows, SCROLLBACK_LINES, SCROLLBACK_BYTES, 0].map(
        String,
      ),
      { input: packTicks([...ticks]), maxBuffer: 16 * 1024 * 1024 },
    );
    if (run.error) throw run.error;
    expect(run.status, run.stderr.toString()).toBe(0);
    const options = {
      backend: "ghostty-webgpu",
      cols,
      rows,
      config: { scrollbackLimit: SCROLLBACK_LINES },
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
    const receiver = new NativeFrameReceiver((frame) => {
      model.apply(frame);
      const tick = ticks[checkpoint++];
      reference.write(
        typeof tick === "string" ? new TextEncoder().encode(tick) : tick,
      );
      const expected = reference.consumeGpuFrame();
      const actual = model.consumeGpuFrame();
      expect(
        Buffer.compare(Buffer.from(expected.cells), Buffer.from(actual.cells)),
        `cell bytes at checkpoint ${checkpoint}`,
      ).toBe(0);
      if (ticks === wrapped && checkpoint === 2) {
        const selection = {
          anchor: { line: 0, column: 0 },
          focus: { line: 0, column: cols - 1 },
          rectangular: false,
        };
        reference.setSelection(selection);
        expect(reference.selectionText(selection)).toBe(wrapped.join(""));
        expect(model.selectionText(selection)).toBe(wrapped.join(""));
        // Native also resends row 0 for the spacer flag used when copying.
        expect(actual.dirtyRanges).toEqual([{ start: 0, end: 1 }]);
        expect(expected.dirtyRanges).toEqual([{ start: 1, end: 1 }]);
      } else {
        expect(actual.dirtyRanges).toEqual(expected.dirtyRanges);
      }
      expect(actual.newGlyphs).toEqual(expected.newGlyphs);
      expect([
        actual.rows,
        actual.cols,
        actual.epoch,
        actual.fullDamage,
        actual.blinkingCells,
      ]).toEqual([
        expected.rows,
        expected.cols,
        expected.epoch,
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
      epochs.add(actual.epoch);
    });
    let offset = 0;
    try {
      for (let pos = 0; pos < run.stdout.length; ) {
        const length = run.stdout.readUInt32LE(pos);
        pos += 4;
        const envelope = decodeFrames(run.stdout.subarray(pos, pos + length));
        pos += length;
        for (const part of envelope) {
          if (part.kind !== "native")
            throw new Error("Expected a native PTY frame");
          expect(part.offset).toBe(offset);
          offset += part.bytes.length;
          receiver.receive(part.bytes);
        }
      }
      expect(checkpoint).toBe(ticks.length);
      if (name === "glyph epoch rollover") expect(epochs.size).toBe(2);
    } finally {
      reference.dispose();
      model.dispose();
    }
  });
}
