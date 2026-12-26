import { requestTerminalFrame } from "@/features/terminal/ghostty/terminalAnimationFrame";
import { ghosttyWasmPath } from "../ghosttyWasmPath";
import { readFile } from "node:fs/promises";
import {
  GPU_CELL_BYTES,
  TeraxGhostty,
  TeraxGhosttyTerminal,
  decodeGpuCell,
} from "@terax/ghostty-core/adapted";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { AdaptedGhosttyTerminalModel } from "../../ghostty/AdaptedGhosttyTerminalModel";
import { linkUriAt } from "../../ghostty/core/ViewportLinkResolver";
import { GhosttySearchEngine } from "../../ghostty/search/GhosttySearchEngine";
import type { GhosttyGpuFrame } from "../../ghostty/GhosttyTerminalModel";
import {
  lineEndColumn,
  wordRange,
} from "../../ghostty/selection/selectionRanges";

const encoder = new TextEncoder();

describe.each(["ghostty-vt", "ghostty-vt-scalar"])(
  "GPU frames from the adapted Ghostty model (%s)",
  (artifact) => {
    let core: TeraxGhostty;

    beforeAll(async () => {
      const file = await readFile(ghosttyWasmPath(`${artifact}.wasm`));
      core = await TeraxGhostty.loadBytes(Uint8Array.from(file).buffer);
    });

    function create(cols = 40, rows = 8) {
      const model = new AdaptedGhosttyTerminalModel(core, {
        backend: "ghostty-webgpu",
        cols,
        rows,
      });
      const reader = new FrameReader();
      return {
        model,
        reader,
        write: (text: string) => model.write(encoder.encode(text)),
        /** Consume a frame and apply it to this model's renderer-side map. */
        frame: (options?: Parameters<typeof model.consumeGpuFrame>[0]) =>
          reader.apply(model.consumeGpuFrame(options)),
      };
    }

    /** A renderer-side glyph map: resets on epoch change, grows with deltas. */
    class FrameReader {
      private epoch = 0;
      private readonly glyphs = new Map<number, string>();

      apply<T extends GhosttyGpuFrame>(frame: T): T {
        if (frame.epoch !== this.epoch) {
          this.glyphs.clear();
          this.epoch = frame.epoch;
        }
        for (const glyph of frame.newGlyphs)
          this.glyphs.set(glyph.id, glyph.text);
        return frame;
      }

      rowText(frame: GhosttyGpuFrame, row: number) {
        const words = new Uint32Array(
          frame.cells.buffer,
          frame.cells.byteOffset,
          frame.cells.byteLength / 4,
        );
        let text = "";
        for (let column = 0; column < frame.cols; column += 1) {
          const id = decodeGpuCell(words, row * frame.cols + column).glyphId;
          if (id === 0) text += " ";
          else text += this.glyphs.get(id) ?? "?";
        }
        return text.trimEnd();
      }
    }

    it("delivers a full first frame, then quiet frames with no damage", () => {
      const { model, write, reader } = create();
      try {
        expect(model.renderFormat()).toBe("soa");
        write("hello \x1b[5mblink\x1b[0m");
        const first = model.consumeGpuFrame();
        expect(model.renderFormat()).toBe("gpu");
        expect(first).toMatchObject({
          rows: 8,
          cols: 40,
          fullDamage: true,
          dirtyRanges: [{ start: 0, end: 7 }],
          damage: { kind: "full" },
          blinkingCells: 5,
        });
        expect(first.cells.byteLength).toBe(40 * 8 * GPU_CELL_BYTES);
        expect(first.cells.buffer).toBe(first.memory.buffer);
        expect(first.glyphCount).toBe(first.newGlyphs.length);
        expect(first.newGlyphs.map((glyph) => glyph.text).join("")).toBe(
          "helobink",
        );
        reader.apply(first);
        expect(reader.rowText(first, 0)).toBe("hello blink");

        const quiet = model.consumeGpuFrame();
        expect(quiet.fullDamage).toBe(false);
        expect(quiet.dirtyRanges).toEqual([]);
        expect(quiet.damage).toEqual({ kind: "none" });
        expect(quiet.newGlyphs).toEqual([]);
        expect(quiet.epoch).toBe(first.epoch);
      } finally {
        model.dispose();
      }
    });

    it("reports only changed rows for an Ink-like full redraw with one changed character", () => {
      const { model, write } = create(60, 14);
      try {
        const body = (spinner: string) =>
          Array.from(
            { length: 12 },
            (_, line) =>
              `\r\x1b[2K${line === 0 ? `\x1b[36m${spinner}\x1b[0m ` : "  "}agent output line ${line}`,
          ).join("\r\n");
        const redraw = (spinner: string) => `\x1b[11A${body(spinner)}`;
        write(body("a"));
        model.consumeGpuFrame();

        write(redraw("a"));
        const same = model.consumeGpuFrame();
        expect(same.dirtyRanges).toEqual([]);
        expect(same.damage).toEqual({ kind: "none" });
        expect(model.deferPresentation()).toBe(false);

        write(redraw("b"));
        const changed = model.consumeGpuFrame();
        expect(changed.dirtyRanges).toEqual([{ start: 0, end: 0 }]);
        expect(changed.damage).toEqual({
          kind: "rows",
          ranges: [{ start: 0, end: 0 }],
        });
        expect(changed.newGlyphs.map((glyph) => glyph.text)).toEqual(["b"]);
      } finally {
        model.dispose();
      }
    });

    it("accumulates record changes across updates a hover forced before the frame", () => {
      const { model, write } = create(40, 8);
      try {
        write(
          "\x1b]8;;https://example.test/x\x1b\\link\x1b]8;;\x1b\\\r\n\r\n\r\n\r\n\r\n\r\n",
        );
        model.consumeGpuFrame();

        write("\x1b[3;1Hrow two changed");
        // A pointer move reads links, which forces a render-state update.
        expect(linkUriAt(model, 0, 1)).toBe("https://example.test/x");
        write("\x1b[6;1Hrow five changed");
        const frame = model.consumeGpuFrame();
        expect(frame.dirtyRanges).toEqual([
          { start: 2, end: 2 },
          { start: 5, end: 5 },
        ]);
      } finally {
        model.dispose();
      }
    });

    it("keeps rows dirtied by an update a hover forced in the SoA format too", () => {
      const { model, write } = create(40, 8);
      try {
        write(
          "\x1b]8;;https://example.test/x\x1b\\link\x1b]8;;\x1b\\\r\n\r\n\r\n\r\n\r\n\r\n",
        );
        model.renderCells();
        model.consumeDamage();

        write("\x1b[3;1Hrow two changed");
        expect(linkUriAt(model, 0, 1)).toBe("https://example.test/x");
        write("\x1b[6;1Hrow five changed");
        expect(model.renderFormat()).toBe("soa");
        // The SoA format reports Ghostty-dirty rows (including the row the
        // cursor left); both edited rows must be present.
        expect(model.consumeDamage()).toEqual({
          kind: "rows",
          ranges: [
            { start: 2, end: 2 },
            { start: 5, end: 6 },
          ],
        });
      } finally {
        model.dispose();
      }
    });

    it.each([
      ["sync", "\x1b[?2026h", "\x1b[?2026l"],
      ["prompt", "\x1b]133;A\x07", "\x1b]133;B\x07"],
    ])(
      "waits for the final %s boundary in a single PTY write",
      (kind, start, end) => {
        const { model, write, frame } = create();
        try {
          frame();
          const damage = vi.fn();
          model.subscribeDamage(damage);
          write(`${start}one`);
          write(`${end}${start}two`);
          expect(model.presentationSuppressed()).toBe(true);
          expect(damage).not.toHaveBeenCalled();
          write(end);
          expect(model.presentationSuppressed()).toBe(false);
          expect(damage).toHaveBeenCalledOnce();
          expect(model.readText(8)).toBe(
            kind === "prompt" ? "one\ntwo" : "onetwo",
          );
        } finally {
          model.dispose();
        }
      },
    );

    it("keeps the new deadline when a packet both resets and restarts a hold", () => {
      vi.useFakeTimers();
      const { model, write, frame } = create();
      try {
        frame();
        const damage = vi.fn();
        model.subscribeDamage(damage);
        write("\x1b[?2026hfirst");
        vi.advanceTimersByTime(900);
        write("\x1b[?2026l\x1b[?2026hsecond");
        vi.advanceTimersByTime(999);
        expect(damage).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        expect(damage).toHaveBeenCalledOnce();
        expect(model.presentationSuppressed()).toBe(false);
        frame();
        write("third");
        expect(damage).toHaveBeenCalledTimes(2);
      } finally {
        model.dispose();
        vi.useRealTimers();
      }
    });

    it("finishes nested writes from a reply before notifying the renderer", () => {
      const { model, write, frame } = create();
      try {
        frame();
        const damage = vi.fn();
        model.subscribeDamage(damage);
        model.setReplySink(() => {
          write("reply content");
          expect(damage).not.toHaveBeenCalled();
        });
        write("\x1b[5n");
        expect(damage).toHaveBeenCalledOnce();
        expect(model.readText(8)).toContain("reply content");
      } finally {
        model.dispose();
      }
    });

    it("honors synchronized output through deferPresentation and then delivers every change", () => {
      const { model, write, frame: consume, reader } = create();
      try {
        write("stable");
        consume();
        write("\x1b[?2026h\x1b[2;1Hpartial");
        expect(model.deferPresentation()).toBe(true);
        write("\x1b[3;1Hcomplete\x1b[?2026l");
        expect(model.deferPresentation()).toBe(false);
        const frame = consume();
        expect(frame.dirtyRanges).toEqual([{ start: 1, end: 2 }]);
        expect(reader.rowText(frame, 1)).toBe("partial");
        expect(reader.rowText(frame, 2)).toBe("complete");
      } finally {
        model.dispose();
      }
    });

    it("recovers an expired synchronization hold when reset and set share a write", () => {
      vi.useFakeTimers();
      const { model, write } = create();
      try {
        write("\x1b[?2026hpartial");
        vi.advanceTimersByTime(1000);
        expect(model.deferPresentation()).toBe(false);
        write("still expired");
        expect(model.deferPresentation()).toBe(false);
        write("\x1b[?2026l\x1b[?2026hnext partial");
        expect(model.deferPresentation()).toBe(true);
        write("complete\x1b[?2026l");
        expect(model.deferPresentation()).toBe(false);
      } finally {
        model.dispose();
        vi.useRealTimers();
      }
    });

    it("keeps overlay damage separate from record damage", () => {
      const { model, write } = create();
      try {
        write("one\r\ntwo\r\nthree");
        model.consumeGpuFrame();
        model.setSelection({
          anchor: { line: 0, column: 0 },
          focus: { line: 1, column: 2 },
          rectangular: false,
        });
        const selected = model.consumeGpuFrame();
        expect(selected.dirtyRanges).toEqual([]);
        expect(selected.damage).toEqual({
          kind: "rows",
          ranges: [{ start: 0, end: 1 }],
        });
        model.setCursorOptions("bar", true);
        const cursor = model.consumeGpuFrame();
        expect(cursor.dirtyRanges).toEqual([]);
        expect(cursor.damage).toEqual({ kind: "full" });
      } finally {
        model.dispose();
      }
    });

    it.each(["abc\u754c", "abc \u754c", "ab  cd"])(
      "preserves real spaces and skips wrap padding in an unpinned range (%s)",
      (text) => {
        const { model, write } = create(4, 3);
        try {
          write(text);
          model.consumeGpuFrame();
          const anchor = { line: 0, column: 0 };
          const focus = { line: 1, column: 1 };
          expect(
            model.selectionText({ anchor, focus, rectangular: false }),
          ).toBe(text);
          expect(
            model.selectionText({
              anchor: focus,
              focus: anchor,
              rectangular: false,
            }),
          ).toBe(text);
          expect(model.trackedSelection()).toBeNull();
          expect(model.consumeGpuFrame().damage.kind).toBe("none");
        } finally {
          model.dispose();
        }
      },
    );

    it.each([
      ["abcdefghijklmnopqr", 1, 3, "bcd\nhij\nnop"],
      ["abcdef  \u754cKL\u{20bb7}2345", 1, 3, "bcd\n \u754c\n\u{20bb7}23"],
      ["abcde\u754cix y z  ", 0, 5, "abcde\n\u754cix y\n z"],
      ["abcde\u754cix y z  ", 5, 5, "\ny\n"],
      ["abcd\u754cefgh\u8a9exyzw\u{20bb7}", 5, 5, "\u754c\n\u8a9e\n\u{20bb7}"],
      ["e\u0301\r\n\r\n\u{20bb7}", 0, 1, "e\u0301\n\n\u{20bb7}"],
      ["ab    \r\n      \r\n      ", 1, 3, "b\n\n"],
    ] as const)(
      "keeps physical rows when copying a rectangle from %s at columns %i to %i",
      (text, left, right, expected) => {
        const { model, write } = create(6, 4);
        try {
          write(text);
          const range = {
            anchor: { line: 2, column: left },
            focus: { line: 0, column: right },
            rectangular: true,
          };
          expect(model.selectionText(range)).toBe(expected);
          model.setSelection(range);
          expect(model.selectionText(range)).toBe(expected);
          expect(model.trackedSelection()).toEqual(range);
        } finally {
          model.dispose();
        }
      },
    );

    it("rejects invalid grids before allocation or changing the current viewport", () => {
      const { model, write } = create();
      const allocate = vi.spyOn(core, "instantiate");
      try {
        write("active");
        for (const [cols, rows] of [
          [0, 24],
          [80, -1],
          [3.5, 1],
          [1, Number.NaN],
          [Number.POSITIVE_INFINITY, 1],
          [4_097, 1],
          [1, 4_097],
          [1_025, 1_024],
        ] as const) {
          expect(() => create(cols, rows)).toThrow(RangeError);
          expect(() => model.resize(cols, rows)).toThrow(RangeError);
        }
        expect(allocate).not.toHaveBeenCalled();
        expect([model.cols, model.rows]).toEqual([40, 8]);
        expect(model.readText(8)).toBe("active");
      } finally {
        allocate.mockRestore();
        model.dispose();
      }
    });

    it("keeps every row across scrollback pages when copying a rectangle", () => {
      const { model, write } = create(100, 8);
      try {
        write("alpha xyz\r\n".repeat(1_000));
        const range = {
          anchor: { line: 999, column: 8 },
          focus: { line: 0, column: 6 },
          rectangular: true,
        };
        model.setSelection(range);
        expect(model.selectionText(range)).toBe(
          Array(1_000).fill("xyz").join("\n"),
        );
      } finally {
        model.dispose();
      }
    });

    it("trims ASCII padding but keeps Unicode spaces in both selection shapes", () => {
      const { model, write } = create(8, 3);
      try {
        write("abc\u3000  \r\nA\u00a0\u202f \r\n\u2003 ");
        const range = {
          anchor: { line: 2, column: 7 },
          focus: { line: 0, column: 0 },
        };
        for (const rectangular of [true, false]) {
          expect(model.selectionText({ ...range, rectangular })).toBe(
            "abc\u3000\nA\u00a0\u202f\n\u2003",
          );
        }
        expect(lineEndColumn(model.readCellLine(0, true))).toBe(4);
        expect(lineEndColumn(model.readCellLine(1, true))).toBe(2);
      } finally {
        model.dispose();
      }
    });

    it("bounds decoded cells per batch when copying narrow columns on a wide grid", () => {
      const { model, write } = create(512, 3);
      const read = vi.spyOn(TeraxGhosttyTerminal.prototype, "readLines");
      try {
        const lines = Array.from({ length: 19 }, (_, i) => String(i));
        write(lines.join("\r\n"));
        read.mockClear();
        expect(
          model.selectionText({
            anchor: { line: 0, column: 0 },
            focus: { line: 18, column: 1 },
            rectangular: true,
          }),
        ).toBe(lines.join("\n"));
        expect(read.mock.calls.map(([from, to]) => [from, to])).toEqual([
          [0, 7],
          [8, 15],
          [16, 18],
        ]);
      } finally {
        read.mockRestore();
        model.dispose();
      }
    });

    it("keeps wide tails on both sides of a batch boundary without moving the pins", () => {
      const { model, write } = create(8, 4);
      const read = vi.spyOn(TeraxGhosttyTerminal.prototype, "readLines");
      try {
        const lines = Array.from({ length: 130 }, (_, i) =>
          i % 2 === 0 ? "abcdef\u754c" : "abcdef\u8a9e",
        );
        write(lines.join("\r\n"));
        const range = {
          anchor: { line: 129, column: 7 },
          focus: { line: 0, column: 7 },
          rectangular: true,
        };
        model.setSelection(range);
        read.mockClear();
        expect(model.selectionText(range)).toBe(
          lines.map((row) => row.slice(-1)).join("\n"),
        );
        expect(read.mock.calls.map(([from, to]) => [from, to])).toEqual([
          [0, 63],
          [64, 127],
          [128, 129],
        ]);
        expect(model.trackedSelection()).toEqual(range);
      } finally {
        read.mockRestore();
        model.dispose();
      }
    });

    it("does not substitute a surviving row for an obsolete selection anchor", () => {
      const { model, write } = create(10, 2);
      try {
        write("first\r\nlast");
        model.consumeGpuFrame();
        expect(model.readCellLine(-1)).toEqual([]);
        expect(model.readCellLine(2)).toEqual([]);
        expect(model.linkSource().readLines(2, 2).size).toBe(0);
        expect(model.readCellLine(1).join("").trimEnd()).toBe("last");
        expect(model.consumeGpuFrame().damage.kind).toBe("none");
      } finally {
        model.dispose();
      }
    });

    it("answers cursor, link, grapheme and line queries without disturbing the frame", () => {
      const { model, write } = create(60, 6);
      try {
        write(
          "see \x1b]8;;https://example.test/a\x1b\\link\x1b]8;;\x1b\\ https://plain.example/path 日本\x1b[2;1Hsecond",
        );
        model.consumeGpuFrame();
        expect(model.cursor()).toMatchObject({ x: 6, y: 1, visible: true });
        expect(linkUriAt(model, 0, 5)).toBe("https://example.test/a");
        expect(linkUriAt(model, 0, 15)).toBe("https://plain.example/path");
        expect(linkUriAt(model, 0, 1)).toBeNull();
        expect(model.grapheme(0, 0)).toBe("s");
        expect(model.readCellLine(1).slice(0, 6).join("")).toBe("second");
        expect(wordRange(model.readCellLine(1), 2)).toEqual({
          start: 0,
          end: 5,
        });
        expect(lineEndColumn(model.readCellLine(1))).toBe(5);
        expect(
          model.selectionText({
            anchor: { line: 0, column: 0 },
            focus: { line: 0, column: 3 },
            rectangular: false,
          }),
        ).toBe("see");
        expect(model.renderFormat()).toBe("gpu");
        const frame = model.consumeGpuFrame();
        expect(frame.damage).toEqual({ kind: "none" });
        expect(frame.dirtyRanges).toEqual([]);
      } finally {
        model.dispose();
      }
    });

    it("includes output coalesced with a search jump before the next draw", () => {
      const { model, write, frame } = create(20, 4);
      const search = new GhosttySearchEngine(
        model,
        vi.fn(),
        requestTerminalFrame,
      );
      const damage = vi.fn(() => search.invalidate());
      try {
        write("ready\r\n");
        frame();
        model.subscribeDamage(damage);
        search.findNext("ready");
        expect(search.matchAt(0, 0)).toBe(2);
        write("ready\r\n");
        expect(damage).toHaveBeenCalledOnce();
        search.refreshOverlay();
        expect(search.matchAt(1, 0)).toBe(1);
        const step = vi.spyOn(model, "stepSearch");
        frame();
        search.refreshOverlay();
        expect(step).not.toHaveBeenCalled();
      } finally {
        search.dispose();
        model.dispose();
      }
    });

    it("moves search highlights with a scroll coalesced into the same draw", () => {
      const { model, write, frame } = create(20, 4);
      const search = new GhosttySearchEngine(
        model,
        vi.fn(),
        requestTerminalFrame,
      );
      try {
        write(`ready\r\n${"other\r\n".repeat(12)}`);
        frame();
        model.subscribeDamage(() => search.invalidate());
        search.findNext("ready");
        expect(search.matchAt(0, 0)).toBe(2);
        expect(model.scrollToBottom()).toBe(true);
        search.refreshOverlay();
        expect(search.viewportMaskBytes()).toBeNull();
      } finally {
        search.dispose();
        model.dispose();
      }
    });

    it("keeps the scrollbar and hit testing on the same row after a search jump", () => {
      const { model, write } = create();
      try {
        write(`target\r\n${"other\r\n".repeat(90)}prompt`);
        const bottom = model.scrollPosition();
        expect(bottom.history).toBeGreaterThan(0);
        model.setSearchQuery("target");
        expect(model.stepSearch(4096).totalMatches).toBe(1);
        model.selectSearchMatch("next");
        expect(model.bufferLineAtViewportRow(0)).toBe(0);
        expect(model.scrollPosition().offset).toBe(bottom.history);
        expect(model.grapheme(0, 0)).toBe("t");

        model.clearSearch();
        expect(model.scrollToBottom()).toBe(true);
        expect(model.viewportOriginLine()).toBe(bottom.history);
        expect(model.scrollPosition()).toEqual(bottom);
        expect(model.grapheme(model.rows - 1, 0)).toBe("p");
      } finally {
        model.dispose();
      }
    });

    it.each(["primary", "alternate"])(
      "does not jump to matches left over from the %s screen",
      (screen) => {
        const { model, write } = create();
        try {
          if (screen === "alternate") write("\x1b[?1049h");
          write("before target\r\n".repeat(4));
          model.setSearchQuery("target");
          expect(model.stepSearch(4096).totalMatches).toBe(4);
          write(screen === "alternate" ? "\x1b[?1049l" : "\x1b[?1049h");
          const status = model.selectSearchMatch("next");
          expect(status.selectedIndex).toBe(-1);
          expect(model.stepSearch(4096).totalMatches).toBe(0);
        } finally {
          model.dispose();
        }
      },
    );

    it("switches formats on demand and forces full damage each way", () => {
      const { model, write } = create(20, 4);
      try {
        write("switch me");
        expect(model.renderCells().codepoint(0)).toBe("s".codePointAt(0));
        expect(model.renderFormat()).toBe("soa");
        const gpuFrame = model.consumeGpuFrame();
        expect(model.renderFormat()).toBe("gpu");
        expect(gpuFrame.fullDamage).toBe(true);
        expect(gpuFrame.newGlyphs.length).toBeGreaterThan(0);
        expect(model.renderCells().codepoint(7)).toBe("m".codePointAt(0));
        expect(model.renderFormat()).toBe("soa");
        expect(model.consumeDamage()).toEqual({ kind: "full" });
        const again = model.consumeGpuFrame();
        expect(again.fullDamage).toBe(true);
        expect(again.epoch).not.toBe(gpuFrame.epoch);
        expect(again.newGlyphs.map((glyph) => glyph.text).join("")).toBe(
          gpuFrame.newGlyphs.map((glyph) => glyph.text).join(""),
        );
      } finally {
        model.dispose();
      }
    });

    it("resynchronizes a new consumer with the full glyph table and every row", () => {
      const { model, write } = create(20, 4);
      try {
        write("abc");
        const first = model.consumeGpuFrame();
        write("\r\ndef");
        const second = model.consumeGpuFrame();
        expect(second.newGlyphs.map((glyph) => glyph.text)).toEqual([
          "d",
          "e",
          "f",
        ]);
        const resync = model.consumeGpuFrame({ resync: true });
        expect(resync.fullDamage).toBe(true);
        expect(resync.dirtyRanges).toEqual([{ start: 0, end: 3 }]);
        expect(resync.epoch).toBe(first.epoch);
        expect(resync.newGlyphs.map((glyph) => glyph.text)).toEqual([
          "a",
          "b",
          "c",
          "d",
          "e",
          "f",
        ]);
        expect(model.consumeGpuFrame().newGlyphs).toEqual([]);
      } finally {
        model.dispose();
      }
    });

    it.each(["release", "compact"] as const)(
      "restores the same content with full damage and a new epoch after %s",
      (operation) => {
        const { model, write, reader, frame: consume } = create(30, 5);
        try {
          write("\x1b[1mbold\x1b[0m text\r\nsecond row");
          const before = consume();
          const textBefore = [0, 1].map((row) => reader.rowText(before, row));
          if (operation === "release") model.releasePresentationResources();
          else model.compactPresentationResources();
          write("!"); // hidden/compacted output must not rebuild presentation by itself
          if (operation === "release") {
            expect(model.diagnostics().bridgeCellCapacity).toBe(0);
          }
          const after = consume();
          expect(after.fullDamage).toBe(true);
          expect(after.dirtyRanges).toEqual([{ start: 0, end: 4 }]);
          // A small glyph table survives compaction (ids stay valid); release frees it.
          if (operation === "release") {
            expect(after.epoch).not.toBe(before.epoch);
          } else {
            expect(after.epoch).toBe(before.epoch);
            expect(after.newGlyphs.map((glyph) => glyph.text)).toEqual(["!"]);
          }
          expect(textBefore).toEqual(["bold text", "second row"]);
          expect([0, 1].map((row) => reader.rowText(after, row))).toEqual([
            "bold text",
            "second row!",
          ]);
          expect(model.diagnostics().bridgeCellCapacity).toBeGreaterThan(0);
        } finally {
          model.dispose();
        }
      },
    );

    it("drops an oversized glyph table on compaction by starting a new epoch", () => {
      const { model, write, reader, frame: consume } = create(80, 30);
      try {
        for (let screen = 0; screen < 2; screen += 1) {
          let text = "\x1b[H";
          for (let index = 0; index < 80 * 30; index += 1) {
            text += String.fromCodePoint(0xf0000 + screen * 2400 + index);
          }
          write(text);
          consume();
        }
        const before = consume({ resync: true });
        expect(before.glyphCount).toBeGreaterThan(2048);
        model.compactPresentationResources();
        const after = consume();
        expect(after.epoch).not.toBe(before.epoch);
        expect(after.fullDamage).toBe(true);
        expect(after.glyphCount).toBe(2400);
        expect(after.newGlyphs).toHaveLength(2400);
        expect(reader.rowText(after, 0).codePointAt(0)).toBe(0xf0000 + 2400);
      } finally {
        model.dispose();
      }
    });

    it("reuses empty glyph batches and restores borrowed views after growth", () => {
      const terminal = core.createTerminal(40, 8);
      try {
        terminal.setRenderFormat("gpu");
        const empty = terminal.updateGpuRenderState().newGlyphs;
        expect(empty.isEmpty).toBe(true);
        expect(terminal.pendingGpuGlyphs()).toBe(empty);
        expect(terminal.gpuGlyphTable()).toBe(empty);

        terminal.write(
          encoder.encode(
            "\x1b]8;;https://example.com\x07界e\u0301\x1b]8;;\x07",
          ),
        );
        const frame = terminal.updateGpuRenderState();
        const glyphs = frame.newGlyphs.toArray();
        expect(glyphs.map((glyph) => glyph.text)).toEqual(["界", "e\u0301"]);
        expect(new TextDecoder().decode(frame.linkBytes)).toContain(
          "https://example.com",
        );
        terminal.acknowledgeGpuGlyphs();
        expect(terminal.pendingGpuGlyphs()).toBe(empty);
        terminal.wasmMemory.grow(1);
        const refreshed = terminal.readGpuRenderState();
        expect(refreshed.newGlyphs).toBe(empty);
        expect(terminal.gpuGlyphTable().toArray()).toEqual(glyphs);
        expect(refreshed.linkOffsets.length).toBeGreaterThan(0);
        expect(refreshed.linkLengths.length).toBe(refreshed.linkOffsets.length);
        expect(new TextDecoder().decode(refreshed.linkBytes)).toContain(
          "https://example.com",
        );

        terminal.setRenderFormat("soa");
        const soa = terminal.updateRenderState();
        expect(soa.graphemeCodepoints).toContain(0x301);
        expect(new TextDecoder().decode(soa.linkBytes)).toContain(
          "https://example.com",
        );
      } finally {
        terminal.dispose();
      }
    });

    it("reads the same cursor in both formats after a memory change", () => {
      const terminal = core.createTerminal(40, 8);
      try {
        terminal.write(encoder.encode("\x1b[2;4H界\x1b[2;5H"));
        const wide = terminal.updateRenderState().cursor;
        expect(wide).toMatchObject({ row: 1, column: 4, wideTail: true });
        terminal.setRenderFormat("gpu");
        expect(terminal.updateGpuRenderState().cursor).toEqual(wide);
        terminal.wasmMemory.grow(1);
        expect(terminal.readGpuRenderState().cursor).toEqual(wide);

        terminal.write(encoder.encode("\x1b[?25l\x1b[6 q\x1b[3;4H"));
        const hidden = terminal.updateGpuRenderState().cursor;
        expect(hidden).toMatchObject({
          row: 2,
          column: 3,
          visible: false,
          style: "bar",
          wideTail: false,
        });
        terminal.setRenderFormat("soa");
        expect(terminal.updateRenderState().cursor).toEqual(hidden);
      } finally {
        terminal.dispose();
      }
    });

    it("reads consecutive event payloads and search spans across memory growth", () => {
      const terminal = core.createTerminal(40, 8);
      try {
        terminal.enableSemanticMarkers(true);
        terminal.write(
          encoder.encode(
            "\x1b]2;Window 界\x07\x1b]133;A\x07prompt\x1b]133;B\x07echo test\x1b]133;C\x07\r\ntarget target\x1b]133;D;17\x07",
          ),
        );
        expect(terminal.drainEvents()).toMatchObject([
          { type: "title", title: "Window 界" },
          { type: "prompt-start", marker: 1 },
          { type: "prompt-end" },
          { type: "end-of-input", marker: 2 },
          { type: "end-of-command", marker: 3, exitCode: 17 },
        ]);
        terminal.setSearchQuery("target");
        const status = terminal.stepSearch(4096);
        expect(status.totalMatches).toBe(2);
        const spans = terminal.searchViewportMatches();
        expect(spans).toMatchObject([
          { row: 1, startColumn: 0, endColumn: 6 },
          { row: 1, startColumn: 7, endColumn: 13 },
        ]);
        terminal.wasmMemory.grow(1);
        expect(terminal.searchStatus()).toEqual(status);
        expect(terminal.searchViewportMatches()).toEqual(spans);
        terminal.write(encoder.encode("\x1b]2;Updated\x07"));
        expect(terminal.drainEvents()).toEqual([
          { type: "title", title: "Updated" },
        ]);
      } finally {
        terminal.dispose();
      }
    });

    it("survives WASM memory growth between update and frame", () => {
      const { model, write, reader, frame: consume } = create(40, 6);
      try {
        write("persistent");
        const first = consume();
        write("\r\nmore text");
        model.cursor(); // forces the update while views are fresh
        const before = first.memory.buffer.byteLength;
        // Grow linear memory (detaching every earlier ArrayBuffer).
        first.memory.grow(1024);
        expect(first.memory.buffer.byteLength).toBeGreaterThan(before);
        const frame = consume();
        expect(frame.cells.byteLength).toBe(40 * 6 * GPU_CELL_BYTES);
        expect(frame.cells.buffer).toBe(frame.memory.buffer);
        expect(reader.rowText(frame, 1)).toBe("more text");
        expect(frame.dirtyRanges).toEqual([{ start: 1, end: 1 }]);
        expect(frame.newGlyphs.map((glyph) => glyph.text).join("")).toBe("mox");
      } finally {
        model.dispose();
      }
    });
  },
);
