import { describe, expect, it, vi } from "vitest";
import { NativeTerminalModel } from "../NativeTerminalModel";
import { decodeNativeFrame, NativeFrameReceiver } from "../nativeFrame";

function wireFrame(row: number, full: boolean, text: string, rows = 1) {
  const bytes = new Uint8Array(42 + (full ? 16 : 0) + 26 * (full ? rows : 1));
  const view = new DataView(bytes.buffer);
  view.setUint32(0, bytes.length, true);
  bytes.set([0x54, 0x56, 0x54, 1], 4);
  view.setUint16(8, full ? 3 : 0, true);
  view.setUint16(10, 1, true);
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
    at += 26;
  }
  return bytes;
}

describe("native terminal model", () => {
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
    model.apply(frame);
    model.setPaneVisible(false);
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
    model.apply(frame);
    expect(model.deferPresentation()).toBe(false);
    expect(model.grapheme(0, 0)).toBe("A");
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
