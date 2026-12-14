import { readFile } from "node:fs/promises";
import { URL as FileURL } from "node:url";
import { TeraxGhostty } from "@terax/ghostty-core/adapted";
import { expect, it, vi } from "vitest";
import { AdaptedGhosttyTerminalModel } from "../../AdaptedGhosttyTerminalModel";
import { NativeTerminalModel } from "../NativeTerminalModel";
import { NativeFrameReceiver } from "../nativeFrame";

const cols = 120;
const rows = 40;
const options = { backend: "ghostty-webgpu", cols, rows } as const;

function wireFrame(full: boolean, changed: number, color = 0, width = cols) {
  const rowSize = width * 16 + 10;
  const bytes = new Uint8Array(42 + changed * rowSize);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, bytes.length, true);
  view.setUint32(4, 0x01545654, true);
  view.setUint16(8, full ? 3 : 0, true);
  view.setUint16(10, width, true);
  view.setUint16(12, rows, true);
  view.setUint32(14, 1, true);
  view.setUint16(36, changed, true);
  for (let row = 0; row < changed; row++) {
    const offset = 42 + row * rowSize;
    view.setUint16(offset, row, true);
    view.setUint32(offset + 12, color ^ row, true);
  }
  return bytes;
}

it("allocates space extents once per grid without changing GPU bytes", () => {
  const model = new NativeTerminalModel(
    options,
    () => true,
    async () => null,
    () => true,
    () => {},
  );
  const receiver = new NativeFrameReceiver((frame) => model.apply(frame));
  const full = wireFrame(true, rows);
  const delta = wireFrame(false, 1);
  const typed = new Uint8Array(delta.length + 4);
  typed.set(delta);
  new DataView(typed.buffer).setUint32(0, typed.length, true);
  typed[7] = 2;
  typed[42 + 2] = 8;
  typed.set([1, 0, 3, 0], delta.length);
  const allocated: number[] = [];
  const Original = Uint16Array;
  vi.stubGlobal(
    "Uint16Array",
    new Proxy(Original, {
      construct(target, args) {
        const view = Reflect.construct(target, args);
        allocated.push(view.byteLength);
        return view;
      },
    }),
  );
  try {
    receiver.receive(full);
    const before = model.consumeGpuFrame().cells.slice();
    expect(allocated).toEqual([]);
    for (let i = 0; i < 50; i++) {
      receiver.receive(typed);
      receiver.receive(delta);
    }
    expect(allocated).toEqual([rows * 4]);
    expect(model.consumeGpuFrame().cells).toEqual(before);
  } finally {
    vi.unstubAllGlobals();
    model.dispose();
  }
});

it("bounds grid, packet and subscription lifetimes through 50 hide and show cycles", async () => {
  const wasm = await readFile(
    new FileURL(
      "../../../../../../../packages/ghostty-core/adapted/ghostty-vt.wasm",
      import.meta.url,
    ),
  );
  const core = await TeraxGhostty.loadBytes(Uint8Array.from(wasm).buffer);
  const adapted = new AdaptedGhosttyTerminalModel(core, options);
  const native = new NativeTerminalModel(
    options,
    () => true,
    async () => null,
    () => true,
    () => {},
  );
  const packetBuffers = new WeakSet<ArrayBufferLike>();
  let packetAllocationBytes = 0;
  const receiver = new NativeFrameReceiver((frame) => {
    if (!packetBuffers.has(frame.bytes.buffer)) {
      packetBuffers.add(frame.bytes.buffer);
      packetAllocationBytes += frame.bytes.buffer.byteLength;
    }
    native.apply(frame);
  });
  const split = (frame: Uint8Array) => [
    frame.subarray(0, 65536),
    frame.subarray(65536),
  ];
  const full = split(wireFrame(true, rows));
  const expected = new Uint8Array(cols * rows * 16);
  const expectedWords = new DataView(expected.buffer);
  for (let row = 0; row < rows; row++)
    expectedWords.setUint32(row * cols * 16 + 4, 0xff0000ff ^ row, true);
  const busy = split(wireFrame(false, rows, 0xff0000ff));
  const idle = wireFrame(false, 0);
  const ordinary = wireFrame(false, 1, 0xff0000ff);
  const encoder = new TextEncoder();
  const input = [
    encoder.encode(`\x1b[H\x1b[31m${"x\r\n".repeat(rows - 1)}x`),
    encoder.encode(`\x1b[H\x1b[32m${"y\r\n".repeat(rows - 1)}y`),
    encoder.encode("\x1b[H\x1b[33mz\x1b[H"),
  ];
  let notifications = 0;
  let adaptedNotifications = 0;
  const unsubscribe = native.subscribeDamage(() => notifications++);
  const unsubscribeAdapted = adapted.subscribeDamage(
    () => adaptedNotifications++,
  );
  function send(parts: readonly Uint8Array[]) {
    for (const part of parts) receiver.receive(part);
  }
  const nativeBuffers = new WeakSet<ArrayBufferLike>();
  const adaptedBuffers = new WeakSet<ArrayBufferLike>();
  let nativeGridBytes = 0;
  let adaptedMemoryBytes = 0;
  let ordinarySubarrays = 0;
  let busySubarrays = 0;
  let quietNotifications = 0;
  function subarrays(action: () => void) {
    const subarray = Uint8Array.prototype.subarray;
    const spy = vi.spyOn(Uint8Array.prototype, "subarray");
    let count = 0;
    spy.mockImplementation(function (this: Uint8Array, ...args) {
      count++;
      return subarray.apply(this, args);
    });
    try {
      action();
    } finally {
      spy.mockRestore();
    }
    return count;
  }
  try {
    for (let cycle = 0; cycle < 50; cycle++) {
      send(full);
      adapted.write(input[0]);
      const nativeGpu = native.consumeGpuFrame();
      const links = native.linkSource();
      for (const bytes of [nativeGpu.cells, links.linkIds, links.rowWrapped]) {
        if (!nativeBuffers.has(bytes.buffer)) {
          nativeGridBytes += bytes.buffer.byteLength;
          nativeBuffers.add(bytes.buffer);
        }
      }
      const adaptedGpu = adapted.consumeGpuFrame();
      if (!adaptedBuffers.has(adaptedGpu.cells.buffer)) {
        adaptedMemoryBytes += adaptedGpu.cells.buffer.byteLength;
        adaptedBuffers.add(adaptedGpu.cells.buffer);
      }

      busySubarrays += subarrays(() => send(busy));
      const busyFrame = native.consumeGpuFrame();
      expect(busyFrame.dirtyRanges).toEqual([{ start: 0, end: rows - 1 }]);
      if (cycle === 0) expect(busyFrame.cells).toEqual(expected);
      adapted.write(input[1]);
      expect(adapted.consumeGpuFrame().dirtyRanges).toEqual([
        { start: 0, end: rows - 1 },
      ]);

      ordinarySubarrays += subarrays(() => receiver.receive(ordinary));
      expect(native.consumeGpuFrame().dirtyRanges).toEqual([
        { start: 0, end: 0 },
      ]);
      adapted.write(input[2]);
      expect(adapted.consumeGpuFrame().dirtyRanges).toEqual([
        { start: 0, end: 0 },
      ]);

      const beforeQuiet = notifications;
      receiver.receive(idle);
      quietNotifications += notifications - beforeQuiet;
      expect(native.consumeGpuFrame().damage.kind).toBe("none");
      expect(adapted.consumeGpuFrame().damage.kind).toBe("none");

      native.setPaneVisible(false);
      receiver.setPaneVisible(false);
      adapted.releasePresentationResources();
      const hidden = native.linkSource();
      expect(hidden.linkIds.buffer.byteLength).toBe(0);
      expect(hidden.rowWrapped.buffer.byteLength).toBe(0);
      expect(native.consumeGpuFrame().cells.buffer.byteLength).toBe(0);
      native.setPaneVisible(true);
      receiver.setPaneVisible(true);
      receiver.reset();
      native.resetPresentation();
    }
    if (process.env.TERAX_VT_RECEIVER_METRICS)
      console.log({
        nativeGridBytes,
        adaptedMemoryBytes,
        packetAllocationBytes,
        ordinarySubarrays,
        busySubarrays,
        quietNotifications,
        notifications,
        adaptedNotifications,
      });
    expect(packetAllocationBytes).toBe(
      128 * 1024 + idle.length + ordinary.length,
    );
    expect(nativeGridBytes).toBe(cols * rows * 20 + rows * 2);
    expect(ordinarySubarrays).toBe(50);
    expect(busySubarrays).toBe(50);
    expect(notifications).toBe(150);
    expect(quietNotifications).toBe(0);
  } finally {
    unsubscribe();
    unsubscribeAdapted();
    adapted.dispose();
    native.dispose();
  }
});

it("reuses separate grids while alternating full-width and split panes", () => {
  function pane(width: number, color: number) {
    const model = new NativeTerminalModel(
      { ...options, cols: width },
      () => true,
      async () => null,
      () => true,
      () => {},
    );
    const receiver = new NativeFrameReceiver((frame) => model.apply(frame));
    const frame = wireFrame(true, rows, color, width);
    return {
      model,
      show() {
        model.setPaneVisible(true);
        model.resetPresentation();
        receiver.receive(frame);
        return model.consumeGpuFrame().cells;
      },
      hide() {
        model.setPaneVisible(false);
      },
    };
  }

  const full = pane(cols, 11);
  const splitLeft = pane(cols / 2, 22);
  const splitRight = pane(cols / 2, 33);
  const seen = new WeakSet<ArrayBufferLike>();
  let bytes = 0;
  function count(buffer: ArrayBufferLike) {
    if (seen.has(buffer)) return;
    seen.add(buffer);
    bytes += buffer.byteLength;
  }
  function color(cells: Uint8Array) {
    return new DataView(cells.buffer, cells.byteOffset).getUint32(4, true);
  }

  try {
    for (let i = 0; i < 50; i++) {
      const fullCells = full.show();
      count(fullCells.buffer);
      expect(color(fullCells)).toBe(11);
      full.hide();

      const left = splitLeft.show();
      const right = splitRight.show();
      count(left.buffer);
      count(right.buffer);
      expect(left.buffer).not.toBe(right.buffer);
      expect(color(left)).toBe(22);
      expect(color(right)).toBe(33);
      splitLeft.hide();
      splitRight.hide();
    }
    if (process.env.TERAX_VT_RECEIVER_METRICS)
      console.log({ alternatingGridBytes: bytes });
    expect(bytes).toBe(cols * rows * 40 + rows * 6);
  } finally {
    full.model.dispose();
    splitLeft.model.dispose();
    splitRight.model.dispose();
  }
});
