import { URL as FileURL } from "node:url";
import { readFile } from "node:fs/promises";
import { NativeTerminalModel } from "@/features/terminal/ghostty/core/NativeTerminalModel";
import { NativeFrameReceiver } from "@/features/terminal/ghostty/core/nativeFrame";
import { createNativePtyOutput } from "@/features/terminal/ghostty/core/nativePtyOutput";
import { registerNativeTick } from "@/features/terminal/ghostty/core/nativeTick";
import { GhosttyCoreRuntime } from "@/features/terminal/ghostty/GhosttyCoreRuntime";
import { requestTerminalFrame } from "@/features/terminal/ghostty/terminalAnimationFrame";
import type {
  WebGlCellRenderer,
  WebGlRendererProfile,
} from "@/features/terminal/ghostty/webgl/WebGlCellRenderer";
import { WebGlTerminalRuntime } from "@/features/terminal/ghostty/webgl/WebGlTerminalRuntime";
import {
  PtyOutputHub,
  type PtyStreamResponse,
} from "@/features/terminal/lib/PtyOutputHub";
import { PtyOutputReceiver } from "@/features/terminal/lib/PtyOutputReceiver";
import { type PtyFrame, tokenBytes } from "@/features/terminal/lib/ptyWire";
import { encodeFrames } from "@/features/terminal/lib/ptyWireFixtures";
import { invoke } from "@tauri-apps/api/core";
import { TeraxGhostty } from "@terax/ghostty-core/adapted";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const COLS = 80;
const ROWS = 24;
const FRAME_PERIOD = 1000 / 60;
const profile: WebGlRendererProfile = {
  metrics: {
    font: {
      family: "monospace",
      size: 14,
      lineHeight: 1.2,
      letterSpacing: 0,
      weight: "400",
    },
    scale: 1,
    deviceCellWidth: 8,
    deviceCellHeight: 16,
    deviceBaseline: 12,
    cellWidth: 8,
    cellHeight: 16,
    baseline: 12,
  },
  theme: {
    background: [0, 0, 0],
    foreground: [255, 255, 255],
    cursor: [255, 255, 255],
    cursorText: [0, 0, 0],
    selection: { color: [80, 80, 80], alpha: 0.5 },
    palette: [],
  },
  scale: 1,
  contrast: { enhancedContrast: 0, alphaCorrection: 0 },
};

function fullFrame(): Uint8Array {
  const rowBytes = 10 + COLS * 16;
  const bytes = new Uint8Array(42 + ROWS * rowBytes);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, bytes.length, true);
  bytes.set([0x54, 0x56, 0x54, 1], 4);
  view.setUint16(8, 3, true);
  view.setUint16(10, COLS, true);
  view.setUint16(12, ROWS, true);
  view.setUint16(36, ROWS, true);
  for (let row = 0; row < ROWS; row++)
    view.setUint16(42 + row * rowBytes, row, true);
  return bytes;
}

it.each(["native", "adapted"] as const)(
  "bounds presentation state and animation callbacks across 50 hide/show cycles with the %s model",
  async (backend) => {
    const wasm =
      backend === "adapted"
        ? await readFile(
            new FileURL(
              "../../../../../../packages/ghostty-core/adapted/ghostty-vt.wasm",
              import.meta.url,
            ),
          )
        : null;
    const core = wasm
      ? new GhosttyCoreRuntime(() =>
          TeraxGhostty.loadBytes(Uint8Array.from(wasm).buffer),
        )
      : null;
    const native = core
      ? null
      : new NativeTerminalModel(
          { backend: "ghostty-webgl", cols: COLS, rows: ROWS },
          () => true,
          async () => null,
          () => true,
          () => {},
        );
    const adapted = await core?.createModel({
      leafId: 1,
      cols: COLS,
      rows: ROWS,
    });
    const model = native ?? adapted;
    if (!model) throw new Error("missing terminal model");

    vi.useFakeTimers();
    const flush = () => vi.advanceTimersByTimeAsync(0);
    const raf = vi.fn((callback: (time: number) => void) =>
      Number(setTimeout(() => callback(performance.now()), FRAME_PERIOD)),
    );
    vi.stubGlobal("requestAnimationFrame", raf);
    vi.stubGlobal("cancelAnimationFrame", clearTimeout);
    const createRenderer = vi.fn(
      () =>
        ({
          configure() {},
          resetModel() {},
          attach() {},
          detach() {},
          dispose() {},
          diagnostics: () => ({
            cpuBufferBytes: COLS * ROWS * 16,
            atlasBytes: 0,
          }),
        }) as unknown as WebGlCellRenderer,
    );
    let listeners = 0;
    const bind = () => {
      listeners++;
      return () => {
        listeners--;
      };
    };
    const runtime = new WebGlTerminalRuntime({
      createRenderer,
      now: () => performance.now(),
      isVisible: () => true,
      isWindowFocused: () => true,
      requestFrame: requestTerminalFrame,
      setTimer: setTimeout,
      clearTimer: clearTimeout,
      bindVisibility: bind,
      bindWindowFocus: bind,
    });
    const surface = {
      isFocused: () => true,
      handleRendererError: (error: Error) => {
        throw error;
      },
      renderFrame: () => model.consumeDamage().kind !== "none",
    };
    const notify = vi.fn(() => runtime.schedule(surface));
    const unsubscribe = model.subscribeDamage(notify);
    const host = {} as HTMLElement;
    let reply: ((response: PtyStreamResponse) => void) | undefined;
    const hub = new PtyOutputHub({
      open: async () => tokenBytes("00000000000000aa"),
      poll: () =>
        new Promise((resolve) => {
          reply = resolve;
        }),
      ack: async () => ({ status: 204, body: new Uint8Array() }),
    });
    const deliver = async (...frames: PtyFrame[]) => {
      if (!reply) throw new Error("no held poll");
      reply({ status: 200, body: encodeFrames(frames) });
      reply = undefined;
      await flush();
    };
    const fail = vi.fn();
    vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
    const tick = native ? registerNativeTick(1, fail) : null;
    const frames = native
      ? new NativeFrameReceiver((frame) => native.apply(frame))
      : null;
    const receiver = new PtyOutputReceiver(
      (bytes) => model.write(bytes),
      (offset) => handle.progress(offset),
      () => {},
    );
    const wire = fullFrame();
    let offset = 0;
    await hub.ensureStream();
    const nativeOutput =
      tick && frames
        ? createNativePtyOutput({
            receive: (chunk) => frames.receive(chunk),
            reset: () => {
              frames.reset();
              native?.resetPresentation();
            },
            requestTick: tick.request,
          })
        : undefined;
    const handle = hub.register(1, receiver, fail, nativeOutput);

    try {
      receiver.start();
      await flush();
      for (let cycle = 0; cycle < 50; cycle++) {
        nativeOutput?.setPaneVisible(true);
        frames?.setPaneVisible(true);
        native?.setPaneVisible(true);
        runtime.acquire(surface, host, profile);
        if (native) {
          await deliver(
            { kind: "native-reset", id: 1, offset },
            { kind: "native-dirty", id: 1 },
          );
          expect(invoke).toHaveBeenCalledTimes(cycle + 1);
          wire[42 + 10 + 4] = cycle;
          await deliver({ kind: "native", id: 1, offset, bytes: wire });
          offset += wire.length;
        } else {
          const bytes = new TextEncoder().encode(`\r${cycle}`);
          await deliver({ kind: "data", id: 1, offset, bytes });
          offset += bytes.length;
        }
        await vi.advanceTimersByTimeAsync(34);
        expect(runtime.diagnostics().submittedFrames).toBe(cycle + 1);
        expect(raf).toHaveBeenCalledTimes(cycle + 1);
        expect(notify).toHaveBeenCalledTimes(cycle + 1);

        nativeOutput?.setPaneVisible(false);
        frames?.setPaneVisible(false);
        native?.setPaneVisible(false);
        model.releasePresentationResources();
        runtime.release(surface);
        if (native) {
          expect(native.consumeGpuFrame().cells.byteLength).toBe(0);
        } else {
          expect(adapted?.diagnostics().bridgeCellCapacity).toBe(0);
        }
        expect(runtime.diagnostics()).toMatchObject({
          activeSlots: 0,
          idleSlots: 1,
          cpuBufferBytes: COLS * ROWS * 16,
          dirtySurfaces: 0,
          frameScheduled: false,
        });
        expect(listeners).toBe(2);
        expect(hub.diagnostics().entries).toBe(1);
      }
      expect(createRenderer).toHaveBeenCalledOnce();
      expect(hub.diagnostics().polls).toBe(native ? 101 : 51);
      if (native) {
        await deliver({ kind: "native", id: 1, offset, bytes: wire });
        expect(invoke).toHaveBeenCalledTimes(50);
        expect(notify).toHaveBeenCalledTimes(50);
        expect(raf).toHaveBeenCalledTimes(50);
      }
      expect(fail).not.toHaveBeenCalled();
    } finally {
      tick?.dispose();
      receiver.dispose();
      hub.dispose();
      unsubscribe();
      runtime.dispose();
      model.dispose();
      core?.dispose();
    }
    expect(listeners).toBe(0);
  },
);
