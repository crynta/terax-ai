import { describe, expect, it, vi } from "vitest";
import { BoundedPtyWriter } from "@/features/terminal/lib/BoundedPtyWriter";
import { createNativeSession } from "@/features/terminal/ghostty/core/nativeSession";
import { NativeTerminalModel } from "../NativeTerminalModel";
import { decodeNativeFrame, NativeFrameReceiver } from "../nativeFrame";
import { createNativePtyOutput } from "../nativePtyOutput";

function wireFrame(
  row: number,
  full: boolean,
  text: string,
  rows = 1,
  cols = 1,
) {
  const stride = 10 + 16 * cols;
  const bytes = new Uint8Array(
    42 + (full ? 16 : 0) + stride * (full ? rows : 1),
  );
  const view = new DataView(bytes.buffer);
  view.setUint32(0, bytes.length, true);
  bytes.set([0x54, 0x56, 0x54, 1], 4);
  view.setUint16(8, full ? 3 : 0, true);
  view.setUint16(10, cols, true);
  view.setUint16(12, rows, true);
  view.setUint32(14, 7, true);
  view.setUint16(18, row, true);
  bytes[22] = 1;
  bytes[23] = 3;
  view.setUint32(28, Number(full), true);
  view.setUint16(36, full ? rows : 1, true);
  let at = 42;
  if (full) {
    view.setUint32(at, 1, true);
    view.setUint32(at + 4, 3, true);
    view.setUint32(at + 8, 1, true);
    view.setUint32(at + 12, text.codePointAt(0) ?? 0, true);
    at += 16;
  }
  for (let index = 0; index < (full ? rows : 1); index++) {
    view.setUint16(at, full ? index : row, true);
    // Glyph id 1, curly underline, blink, RGB 42/66/70.
    view.setUint32(at + 8, text ? 0x2300_0001 : 0, true);
    view.setUint32(at + 12, 0xff46_422a, true);
    at += stride;
  }
  return bytes;
}

/** Add a TVT v2 space extent after the final row of a fixture without links. */
function withSpaces(bytes: Uint8Array, first: number, end: number) {
  const packet = new Uint8Array(bytes.length + 4);
  packet.set(bytes);
  const view = new DataView(packet.buffer);
  const stride = 10 + view.getUint16(10, true) * 16;
  view.setUint32(0, packet.length, true);
  packet[7] = 2;
  packet[bytes.length - stride + 2] |= 8;
  view.setUint16(bytes.length, first, true);
  view.setUint16(bytes.length + 2, end, true);
  return packet;
}

describe("native terminal model", () => {
  it("owns bitmap pixels across placement changes and clears them on presentation reset", () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1 },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const packet = (words: number[]) => {
      const frame = wireFrame(0, true, "A");
      const bytes = new Uint8Array(frame.length + words.length * 4);
      bytes.set(frame);
      const view = new DataView(bytes.buffer);
      view.setUint32(0, bytes.length, true);
      bytes[8] |= 4;
      for (const [i, value] of words.entries())
        view.setUint32(frame.length + 4 * i, value, true);
      return bytes;
    };
    const bytes = packet([
      1, 7, 1, 1, 4, 1, 7, 1, 7, 2, 0, -1, 0, 0, 10, 20, 0, 0, 1, 1,
    ]);
    const receiver = new NativeFrameReceiver((next) => model.apply(next));
    expect(receiver.receive(bytes)).toBe(false);
    bytes.fill(0);
    expect(receiver.receive(Uint8Array.of(153, 102))).toBe(false);
    expect(model.images).toBeUndefined();
    expect(receiver.receive(Uint8Array.of(51, 255))).toBe(true);
    expect(model.images?.placements[0][3]).toBe(-1);
    const image = model.images?.bitmaps.get(7);
    expect(image?.pixels[0]).toBe(153);
    model.apply(decodeNativeFrame(packet([0, 1, 7, 0])));
    expect(model.images?.bitmaps.get(7)).toBe(image);
    expect(model.images?.placements).toEqual([]);
    model.resetPresentation();
    expect(model.images).toBeUndefined();
    expect(() => decodeNativeFrame(packet([1, 1, 0, 1, 4]))).toThrow();
    expect(() => decodeNativeFrame(packet([65537]))).toThrow();
    expect(() =>
      decodeNativeFrame(packet([1, 7, 8192, 8192, 8192 ** 2])),
    ).toThrow();
    expect(() =>
      decodeNativeFrame(packet([2, 7, 1, 1, 4, 7, 1, 1, 4])),
    ).toThrow();
    const header = packet([
      2,
      1,
      2660,
      1520,
      2660 * 1520 * 4,
      2,
      1,
      1,
      3,
      2,
      1,
      2,
      0,
    ]);
    expect(receiver.receive(header)).toBe(false);
    expect(receiver.receive(new Uint8Array(65536))).toBe(false);
    receiver.setPaneVisible(false);
    receiver.setPaneVisible(true);
    expect(receiver.receive(header)).toBe(false);
    const total = 2660 * 1520 * 4;
    const chunk = new Uint8Array(65536);
    for (let i = 0; i < Math.floor(total / chunk.length); i++)
      expect(receiver.receive(chunk)).toBe(false);
    expect(receiver.receive(new Uint8Array((total % chunk.length) - 1))).toBe(
      false,
    );
    expect(model.images).toBeUndefined();
    expect(receiver.receive(Uint8Array.of(12, 4, 5, 6))).toBe(true);
    expect(model.images?.bitmaps.get(1)?.pixels.at(-1)).toBe(12);
    expect(model.images?.bitmaps.get(2)?.pixels).toEqual(
      Uint8Array.of(4, 5, 6),
    );
  });
  it("uses a cancelled read only after the shell exits", async () => {
    const writer = new BoundedPtyWriter(vi.fn());
    const session = {
      writer,
      leafId: 1,
      visible: true,
      disposed: false,
      shellExited: false,
      commandTracked: false,
      pty: {
        id: 1,
        write: vi.fn(),
        resize: vi.fn(),
        setColors: vi.fn(),
        close: vi.fn(),
      },
    };
    const { model } = createNativeSession(
      session,
      { backend: "ghostty-webgpu", cols: 1, rows: 1 },
      () => true,
    );
    if (!(model instanceof NativeTerminalModel)) throw new Error("No model");
    const point = { line: 0, column: 0 };
    const range = { anchor: point, focus: point, rectangular: false };
    try {
      model.apply(decodeNativeFrame(wireFrame(0, true, "A")));
      const live = model.selectionTextAsync(range);
      writer.clear();
      await expect(live).rejects.toThrow("Terminal output is unavailable");
      const exiting = model.selectionTextAsync(range);
      session.shellExited = true;
      writer.clear();
      await expect(exiting).resolves.toBe("A");
    } finally {
      model.dispose();
      writer.dispose();
    }
  });

  it("only falls back to cached selection text if the whole range is visible", async () => {
    const read = vi.fn(async (): Promise<string | null> => null);
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1 },
      vi.fn(),
      read,
      vi.fn(),
      vi.fn(),
    );
    model.apply({
      ...decodeNativeFrame(wireFrame(0, true, "A")),
      metadata: { modes: [], history: 2, offset: 1, origin: 1, kittyFlags: 0 },
    });
    const range = (start: number, end: number) => ({
      anchor: { line: start, column: 0 },
      focus: { line: end, column: 0 },
      rectangular: false,
    });
    read.mockResolvedValueOnce("B\nA");
    expect(await model.selectionTextAsync(range(0, 1))).toBe("B\nA");
    // After shell exit the menu can still preview the visible row.
    expect(model.selectionText(range(0, 1))).toBe("A");
    expect(await model.selectionTextAsync(range(1, 1))).toBe("A");
    expect(await model.selectionTextAsync(range(0, 1))).toBe("");
    expect(await model.selectionTextAsync(range(2, 1))).toBe("");
    read.mockRejectedValueOnce(new Error("queue full"));
    await expect(model.selectionTextAsync(range(1, 1))).rejects.toThrow(
      "queue full",
    );
    const wider = range(1, 1);
    wider.focus.column = 1;
    expect(await model.selectionTextAsync(wider)).toBe("");
    const resizing = model.selectionTextAsync(range(1, 1));
    model.resize(2, 1);
    expect(await resizing).toBe("");
    model.resize(1, 1);
    const pending = model.selectionTextAsync(range(1, 1));
    model.apply(decodeNativeFrame(wireFrame(0, true, "B")));
    expect(await pending).toBe("");
  });

  it("keeps Unicode spaces while trimming ASCII padding after a soft wrap", async () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 4, rows: 2 },
      vi.fn(),
      async () => null,
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(wireFrame(0, true, "A", 2, 4));
    const at = frame.rowOffset;
    const next = at + 10 + 16 * 4;
    frame.data.setUint32(at + 8 + 16, 0x4000_0002, true);
    frame.data.setUint16(next + 2, 1, true);
    frame.data.setUint32(next + 8, 3, true);
    model.apply({
      ...frame,
      glyphs: [
        ...frame.glyphs,
        { id: 2, style: 0, text: "\u3000" },
        { id: 3, style: 0, text: "\u00a0" },
      ],
    });
    model.consumeGpuFrame();
    const range = {
      anchor: { line: 1, column: 3 },
      focus: { line: 0, column: 0 },
      rectangular: false,
    };
    expect(await model.selectionTextAsync(range)).toBe("A\u3000 \u00a0");
    expect(
      await model.selectionTextAsync({ ...range, rectangular: true }),
    ).toBe("A\u3000\n\u00a0");

    // A continuation that contains only ASCII padding does not end the
    // preceding line with spaces.
    const delta = decodeNativeFrame(
      withSpaces(wireFrame(1, false, "A", 2, 4), 0, 1),
    );
    delta.data.setUint16(delta.rowOffset + 2, 9, true);
    delta.data.setUint32(delta.rowOffset + 8, 0, true);
    model.apply(delta);
    expect(await model.selectionTextAsync(range)).toBe("A\u3000");
    model.dispose();
  });

  it("distinguishes a selected blank row from a row of typed spaces", async () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 2, rows: 3 },
      vi.fn(),
      async () => null,
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(
      withSpaces(wireFrame(0, true, "A", 3, 2), 1, 2),
    );
    const stride = 10 + 2 * 16;
    frame.data.setUint32(frame.rowOffset + stride + 8, 0, true);
    frame.data.setUint32(frame.rowOffset + stride * 2 + 8, 0, true);
    model.apply(frame);
    const anchor = { line: 0, column: 0 };
    const focus = { line: 2, column: 0 };
    const range = { anchor, focus, rectangular: false };
    expect(await model.selectionTextAsync(range)).toBe("A");
    expect(
      await model.selectionTextAsync({ ...range, rectangular: true }),
    ).toBe("A\n\n");
    expect(
      await model.selectionTextAsync({
        ...range,
        focus: { line: 2, column: 1 },
      }),
    ).toBe("A\n\n");
    const gpu = model.consumeGpuFrame().cells.slice();
    model.apply(decodeNativeFrame(wireFrame(2, false, "", 3, 2)));
    expect(model.consumeGpuFrame().cells).toEqual(gpu);
    expect(
      await model.selectionTextAsync({
        ...range,
        focus: { line: 2, column: 1 },
      }),
    ).toBe("A");
    const delta = decodeNativeFrame(wireFrame(2, false, "A", 3, 2));
    model.apply(delta);
    expect(await model.selectionTextAsync(range)).toBe("A\n\nA");
    model.dispose();
  });

  it("reads space bounds between sparse links and the next row across chunks", () => {
    const raw = wireFrame(0, true, "A", 2, 2);
    const table = decodeNativeFrame(raw).rowOffset;
    const second = table + 10 + 2 * 16;
    const uri = new TextEncoder().encode("https://example.org/");
    const rowOffset = table + 8 + uri.length;
    const metadata = new TextEncoder().encode(
      JSON.stringify({
        modes: [],
        kittyFlags: 3,
        offset: 0,
        history: 0,
        origin: 0,
      }),
    );
    const packet = Uint8Array.of(
      ...raw.subarray(0, table),
      ...[1, 0, 0, 0, uri.length, 0, 0, 0],
      ...uri,
      ...raw.subarray(table, second - 2),
      ...[1, 0, 0, 0, 1, 0, 0, 0], // one link at column zero, id 1
      ...[1, 0, 2, 0], // one explicit space at column one
      ...raw.subarray(second),
      ...[metadata.length, 0, 0, 0],
      ...metadata,
    );
    new DataView(packet.buffer).setUint32(0, packet.length, true);
    packet[7] = 2;
    packet[32] = 1;
    packet[rowOffset + 2] = 8;
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 2, rows: 2 },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const receiver = new NativeFrameReceiver((frame) => model.apply(frame));
    const split = second + 8 + uri.length + 7;
    expect(receiver.receive(packet.subarray(0, split))).toBe(false);
    expect(receiver.receive(packet.subarray(split))).toBe(true);
    expect(model.linkSource().hyperlinkAt(0)).toBe("https://example.org/");
    expect(model.linkSource().hyperlinkAt(1)).toBeNull();
    expect(model.grapheme(1, 0)).toBe("A");
    expect(model.kittyKeyboardFlags()).toBe(3);
    model.dispose();
  });

  it("validates the version and bounds of optional row metadata", () => {
    const raw = wireFrame(0, true, "A", 2, 4);
    for (const [first, end] of [
      [0, 0],
      [3, 2],
      [0, 5],
    ]) {
      expect(() => decodeNativeFrame(withSpaces(raw, first, end))).toThrow(
        /space/i,
      );
    }
    const legacy = withSpaces(raw, 0, 3);
    legacy[7] = 1;
    expect(() => decodeNativeFrame(legacy)).toThrow();
    const unknown = raw.slice();
    unknown[7] = 3;
    expect(() => decodeNativeFrame(unknown)).toThrow(/header/i);
    const short = withSpaces(raw, 0, 3).slice(0, -2);
    new DataView(short.buffer).setUint32(0, short.length, true);
    expect(() => decodeNativeFrame(short)).toThrow();
  });

  it("treats a wrap spacer after a cursor gap as part of the next row", async () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 3, rows: 2 },
      vi.fn(),
      async () => null,
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(wireFrame(0, true, "界", 2, 3));
    const next = frame.rowOffset + 10 + 16 * 3;
    frame.data.setUint16(frame.rowOffset + 2, 4, true);
    frame.data.setUint32(frame.rowOffset + 8, 0, true);
    frame.data.setUint16(next + 2, 1, true);
    frame.data.setUint32(next + 8, 0x4000_0001, true);
    model.apply(frame);
    const focus = { line: 0, column: 2 };
    const range = { anchor: { line: 0, column: 0 }, focus, rectangular: false };
    expect(await model.selectionTextAsync(range)).toBe("\n界");
    expect(await model.selectionTextAsync({ ...range, anchor: focus })).toBe(
      "界",
    );
    expect(
      await model.selectionTextAsync({ ...range, rectangular: true }),
    ).toBe("");
    model.dispose();
  });

  it("unwraps cached text without joining rectangular selections", async () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 2 },
      vi.fn(),
      async () => null,
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(wireFrame(0, true, "A", 2));
    // A one-cell row takes 26 bytes. The next row continues the first.
    frame.data.setUint16(frame.rowOffset + 26 + 2, 1, true);
    model.apply(frame);
    const range = {
      anchor: { line: 1, column: 0 },
      focus: { line: 0, column: 0 },
      rectangular: false,
    };
    expect(await model.selectionTextAsync(range)).toBe("AA");
    expect(
      await model.selectionTextAsync({ ...range, rectangular: true }),
    ).toBe("A\nA");
  });

  it("omits a wide wrap spacer but preserves a real space at the same column", async () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 4, rows: 2 },
      vi.fn(),
      async () => null,
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(wireFrame(0, true, "a", 2, 4));
    const { data, rowOffset } = frame;
    const next = rowOffset + 10 + 4 * 16;
    data.setUint16(rowOffset + 2, 4, true); // Ends with a wide spacer head.
    data.setUint32(rowOffset + 8 + 16, 2, true);
    data.setUint32(rowOffset + 8 + 32, 3, true);
    data.setUint16(next + 2, 1, true); // Continues the previous row.
    data.setUint32(next + 8, 0x4000_0004, true);
    const glyphs = Array.from("abc界", (text, i) => ({
      id: i + 1,
      text,
      style: 0,
    }));
    model.apply({ ...frame, glyphs });
    const gpu = model.consumeGpuFrame().cells.slice();
    const range = {
      anchor: { line: 0, column: 0 },
      focus: { line: 1, column: 1 },
      rectangular: false,
    };
    expect(await model.selectionTextAsync(range)).toBe("abc界");
    const tail = { line: 1, column: 1 };
    const padding = { line: 0, column: 3 };
    for (const rectangular of [true, false]) {
      const cell = { anchor: tail, focus: tail, rectangular };
      expect(await model.selectionTextAsync(cell)).toBe("界");
      const edge = { ...cell, anchor: range.anchor, focus: padding };
      expect(await model.selectionTextAsync(edge)).toBe(
        rectangular ? "abc" : "abc界",
      );
    }
    expect(
      await model.selectionTextAsync({
        anchor: tail,
        focus: { line: 0, column: 1 },
        rectangular: true,
      }),
    ).toBe("b\n界");
    expect(model.readCellLine(0)).toEqual(["a", "b", "c", ""]);
    expect(model.readCellLine(0, true)).toEqual(["a", "b", "c"]);
    expect(model.readCellLine(1, true).slice(0, 2)).toEqual(["界", ""]);
    expect(model.linkSource().rowWrapped).toEqual(new Uint8Array([0, 1]));

    // Clearing just the row flag restores an ordinary blank before the glyph.
    const delta = decodeNativeFrame(wireFrame(0, false, "a", 2, 4));
    delta.bytes.set(
      frame.bytes.subarray(rowOffset + 8, next - 2),
      delta.rowOffset + 8,
    );
    model.apply(delta);
    expect(model.consumeGpuFrame().cells).toEqual(gpu);
    expect(await model.selectionTextAsync(range)).toBe("abc 界");
    expect(model.readCellLine(0)).toEqual(["a", "b", "c", " "]);
    expect(model.readCellLine(0, true)).toEqual(["a", "b", "c", " "]);
    expect(await model.selectionTextAsync({ ...range, focus: padding })).toBe(
      "abc",
    );
  });

  it("declines a cached linear copy if the displaced wide glyph is not visible", async () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 2, rows: 1 },
      vi.fn(),
      async () => null,
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(wireFrame(0, true, "a", 1, 2));
    frame.data.setUint16(frame.rowOffset + 2, 4, true);
    model.apply(frame);
    const range = {
      anchor: { line: 0, column: 0 },
      focus: { line: 0, column: 1 },
      rectangular: false,
    };
    expect(model.selectionText(range)).toBe("a");
    expect(await model.selectionTextAsync(range)).toBe("");
    expect(
      await model.selectionTextAsync({ ...range, rectangular: true }),
    ).toBe("a");
  });

  it("applies a frame only after every chunk and translates the fallback cell fields", () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1 },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const receiver = new NativeFrameReceiver((frame) => model.apply(frame));
    const bytes = wireFrame(0, true, "A");
    expect(receiver.receive(bytes.subarray(0, 2))).toBe(false);
    expect(receiver.receive(bytes.subarray(2, 45))).toBe(false);
    expect(model.deferPresentation()).toBe(true);
    expect(receiver.receive(bytes.subarray(45))).toBe(true);
    expect(model.deferPresentation()).toBe(false);
    const packed = model.consumeGpuFrame();
    expect(packed.cells).toEqual(bytes.slice(66, 82));
    expect(packed.newGlyphs).toEqual([{ id: 1, text: "A", style: 3 }]);
    expect(model.cursor()).toEqual({
      x: 0,
      y: 0,
      visible: true,
      blinking: true,
      style: "bar",
    });
    const soa = model.renderCells();
    expect(soa.codepoint(0)).toBe(65);
    expect(soa.foreground(0)).toEqual([42, 66, 70]);
    expect(soa.underlineStyle(0)).toBe(3);
  });

  it("keeps neighboring rows and requests a glyph table on surface resync", () => {
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 2 },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const receiver = new NativeFrameReceiver((frame) => model.apply(frame));
    receiver.receive(wireFrame(0, true, "a", 2));
    expect(model.consumeGpuFrame().fullDamage).toBe(true);
    receiver.receive(wireFrame(1, false, "", 2));
    const delta = model.consumeGpuFrame();
    expect(delta.fullDamage).toBe(false);
    expect(delta.dirtyRanges).toEqual([{ start: 1, end: 1 }]);
    expect(delta.newGlyphs).toEqual([]);
    expect(model.grapheme(0, 0)).toBe("a");
    expect(model.grapheme(1, 0)).toBe(" ");
    const resync = model.consumeGpuFrame({ resync: true });
    expect(resync.fullDamage).toBe(true);
    expect(resync.newGlyphs).toEqual([{ id: 1, text: "a", style: 3 }]);
  });

  it("keeps prior dimensions held until a matching full frame arrives", () => {
    const resizePty = vi.fn();
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1 },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      resizePty,
    );
    model.apply(decodeNativeFrame(wireFrame(0, true, "A")));
    model.resize(1, 2);
    model.setPixelSize(9, 36);
    model.setPixelSize(9, 36);
    expect(resizePty).toHaveBeenCalledExactlyOnceWith(1, 2, 9, 36);
    model.apply(decodeNativeFrame(wireFrame(0, false, "")));
    expect(model.deferPresentation()).toBe(true);
    model.apply(decodeNativeFrame(wireFrame(0, true, "A", 2)));
    expect(model.deferPresentation()).toBe(false);
    expect(model.consumeGpuFrame().dirtyRanges).toEqual([{ start: 0, end: 1 }]);
  });

  it("delivers semantic events once when a refresh repeats an acknowledged event", () => {
    const onEvent = vi.fn();
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1, onEvent },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const full = decodeNativeFrame(wireFrame(0, true, "A"));
    const first = { type: "title", title: "first" } as const;
    const second = { type: "title", title: "second" } as const;
    const metadata = {
      modes: [],
      kittyFlags: 0,
      offset: 0,
      history: 0,
      origin: 0,
      eventStart: 1,
    };
    model.apply({ ...full, metadata: { ...metadata, events: [first] } });
    model.resetPresentation();
    model.apply({
      ...full,
      metadata: { ...metadata, events: [first, second] },
    });
    expect(onEvent.mock.calls).toEqual([[first], [second]]);
  });

  it("keeps semantic events but discards presentation while hidden", () => {
    const onEvent = vi.fn();
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1, onEvent },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const frame = decodeNativeFrame(wireFrame(0, true, "A"));
    const search = {
      active: true,
      pending: false,
      complete: true,
      generation: 0,
      totalMatches: 1,
      selectedIndex: 0,
    };
    model.apply({
      ...frame,
      metadata: {
        modes: [],
        history: 0,
        offset: 0,
        origin: 0,
        kittyFlags: 0,
        search,
        searchMatches: [
          { row: 0, startColumn: 0, endColumn: 1, selected: true },
        ],
      },
    });
    expect(model.searchViewportMatches()).toHaveLength(1);
    model.setPaneVisible(false);
    expect(model.searchViewportMatches()).toEqual([]);
    expect(model.stepSearch()).toEqual(search);
    const title = { type: "title", title: "hidden" } as const;
    model.apply({
      ...frame,
      metadata: {
        modes: [],
        history: 0,
        offset: 0,
        origin: 0,
        kittyFlags: 0,
        eventStart: 1,
        events: [title],
      },
    });
    expect(onEvent).toHaveBeenCalledExactlyOnceWith(title);
    expect(model.deferPresentation()).toBe(true);
    expect(model.renderCells().length).toBe(0);
    model.setPaneVisible(true);
    model.apply(frame);
    expect(model.deferPresentation()).toBe(true);
    model.resetPresentation();
    const invalid = { ...frame, glyphs: [{ id: 2, text: "B", style: 0 }] };
    expect(() => model.apply(invalid)).toThrow("out of order");
    expect(model.consumeGpuFrame().cells.byteLength).toBe(0);
    model.apply(frame);
    expect(model.deferPresentation()).toBe(false);
    expect(model.grapheme(0, 0)).toBe("A");
  });

  it("drops partial presentation on hide without acknowledging undelivered events", () => {
    const onEvent = vi.fn();
    const model = new NativeTerminalModel(
      { backend: "ghostty-webgpu", cols: 1, rows: 1, onEvent },
      vi.fn(),
      vi.fn(),
      vi.fn(),
      vi.fn(),
    );
    const receiver = new NativeFrameReceiver((frame) => model.apply(frame));
    const requestTick = vi.fn();
    const output = createNativePtyOutput({
      receive: (bytes) => receiver.receive(bytes),
      reset: () => {
        receiver.reset();
        model.resetPresentation();
      },
      requestTick,
    });
    const cursor = { received: 0, target: 0, sent: 0, confirmed: 0 };
    const data = (offset: number, bytes: Uint8Array) =>
      output.deliver({ kind: "native", id: 1, offset, bytes }, cursor);
    const reset = (offset: number) =>
      output.deliver({ kind: "native-reset", id: 1, offset }, cursor);
    const prefix = new Uint8Array(64 * 1024);
    const maxFrame = 12 * 1024 * 1024;
    new DataView(prefix.buffer).setUint32(0, maxFrame, true);
    expect(data(0, prefix)).toBe(prefix.length);
    expect(cursor.received).toBe(prefix.length);
    expect(receiver).toMatchObject({
      packet: { byteLength: maxFrame },
      length: maxFrame,
      used: prefix.length,
    });

    output.setPaneVisible(false);
    receiver.setPaneVisible(false);
    model.setPaneVisible(false);
    // Only the four-byte header remains after dropping the partial frame.
    expect(receiver).toMatchObject({
      packet: { byteLength: 4 },
      length: 0,
      used: 0,
    });
    const stale = Uint8Array.of(0, 0, 0, 0);
    expect(data(prefix.length, stale)).toBe(0);
    reset(prefix.length + stale.length);
    expect(cursor.received).toBe(prefix.length);
    expect(onEvent).not.toHaveBeenCalled();
    expect(requestTick).not.toHaveBeenCalled();

    output.setPaneVisible(true);
    receiver.setPaneVisible(true);
    model.setPaneVisible(true);
    expect(data(prefix.length, stale)).toBe(0);
    const full = wireFrame(0, true, "B");
    const title = { type: "title", title: "replayed" } as const;
    const metadata = new TextEncoder().encode(
      JSON.stringify({
        modes: [],
        kittyFlags: 0,
        offset: 0,
        history: 0,
        origin: 0,
        eventStart: 1,
        events: [title],
      }),
    );
    const replacement = new Uint8Array(full.length + 4 + metadata.length);
    replacement.set(full);
    const view = new DataView(replacement.buffer);
    view.setUint32(0, replacement.length, true);
    view.setUint32(full.length, metadata.length, true);
    replacement.set(metadata, full.length + 4);
    const offset = prefix.length + stale.length;
    reset(offset);
    expect(data(offset, replacement)).toBe(replacement.length);
    expect(cursor.received).toBe(offset + replacement.length);
    expect(model.grapheme(0, 0)).toBe("B");
    expect(onEvent).toHaveBeenCalledExactlyOnceWith(title);
  });

  it("can discard an incomplete frame before applying a replacement", () => {
    const applied = vi.fn();
    const receiver = new NativeFrameReceiver(applied);
    const first = wireFrame(0, true, "A");
    receiver.receive(first.subarray(0, 51));
    receiver.reset();
    receiver.receive(wireFrame(0, true, "B"));
    expect(applied).toHaveBeenCalledTimes(1);
    expect(applied.mock.calls[0][0].glyphs[0].text).toBe("B");
  });
});
