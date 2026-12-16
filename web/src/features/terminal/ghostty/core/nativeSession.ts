import type { GhosttyTerminalModelOptions } from "@/features/terminal/ghostty/GhosttyTerminalModel";
import { ghosttyBlocks } from "@/features/terminal/ghostty/blockSessionRegistry";
import type { TerminalCoreSession } from "../terminalCoreSession";
import type { PtySession } from "../../lib/ptyBridge";
import type { BoundedPtyWriter } from "@/features/terminal/lib/BoundedPtyWriter";
import type { NativeInput } from "@/features/terminal/ghostty/input/nativeInput";
import { invoke } from "@tauri-apps/api/core";
import { Key, KeyAction, Mods } from "@terax/ghostty-core/protocol";
import { NativeTerminalModel } from "./NativeTerminalModel";
import { NativeFrameReceiver } from "./nativeFrame";
import { createNativePtyOutput } from "./nativePtyOutput";
import { registerNativeTick } from "./nativeTick";

const MAX_PENDING_CONTROL_COMMANDS = 2048;
const textEncoder = new TextEncoder();

type NativeTerminalState = {
  readonly leafId: number;
  readonly pty: PtySession | null;
  readonly visible: boolean;
  readonly disposed: boolean;
  readonly shellExited: boolean;
  commandTracked: boolean;
  readonly writer: Pick<BoundedPtyWriter, "enqueue">;
};

export function createNativeSession(
  session: NativeTerminalState,
  options: GhosttyTerminalModelOptions,
  onFrame: () => boolean,
): TerminalCoreSession {
  const writer = session.writer;
  let pendingControls = 0;
  const enqueueControl = (
    run: (id: number) => Promise<unknown>,
    cancel?: () => void,
  ): boolean => {
    if (pendingControls >= MAX_PENDING_CONTROL_COMMANDS) return false;
    pendingControls++;
    const accepted = writer.enqueue({
      byteLength: 0,
      run(id) {
        pendingControls--;
        return run(id);
      },
      cancel() {
        pendingControls--;
        cancel?.();
      },
    });
    if (!accepted) pendingControls--;
    return accepted;
  };
  let pendingFit: [number, number, number, number] | null = null;
  const resize = (
    cols: number,
    rows: number,
    pixelWidth: number,
    pixelHeight: number,
  ) => {
    if (!session.pty) {
      pendingFit = [cols, rows, pixelWidth, pixelHeight];
      return;
    }
    enqueueControl((id) =>
      invoke("pty_resize", { id, cols, rows, pixelWidth, pixelHeight }),
    );
  };
  const model = new NativeTerminalModel(
    options,
    (intent) =>
      enqueueControl((id) => invoke("pty_native_intent", { id, intent })),
    (intent) => {
      if (!session.pty) return Promise.resolve(null);
      return new Promise((resolve, reject) => {
        const unavailable = (error: unknown) => {
          if (
            intent.kind === "text" &&
            session.shellExited &&
            !session.disposed
          )
            resolve(null);
          else reject(error);
        };
        const cancel = () =>
          unavailable(new Error("Terminal output is unavailable"));
        if (
          !enqueueControl(
            (id) =>
              invoke<string | null>("pty_native_intent", { id, intent }).then(
                resolve,
                unavailable,
              ),
            cancel,
          )
        )
          cancel();
      });
    },
    (input) => enqueueNativeTerminalInput(session, input),
    resize,
  );
  const frames = new NativeFrameReceiver((frame) => {
    if (onFrame()) model.apply(frame);
  });
  let output: ReturnType<typeof createNativePtyOutput> | undefined;

  return {
    model,
    setPaneVisible(visible) {
      output?.setPaneVisible(visible);
      frames.setPaneVisible(visible);
      return model.setPaneVisible(visible);
    },
    flushFit() {
      if (!pendingFit) return;
      resize(...pendingFit);
      pendingFit = null;
    },
    connectOutput(id: number, fail: (error: unknown) => void) {
      const tick = registerNativeTick(id, (error) => {
        tick.dispose();
        fail(error);
      });
      const connection = createNativePtyOutput({
        receive: (bytes) => frames.receive(bytes),
        reset: () => {
          frames.reset();
          model.resetPresentation();
        },
        requestTick: tick.request,
      });
      output = connection;
      connection.setPaneVisible(session.visible);
      return {
        ...connection,
        refresh: () => tick.request(true),
        dispose: () => {
          tick.dispose();
          frames.reset();
          output = undefined;
        },
      };
    },
  };
}

function enqueueNativeTerminalInput(
  session: NativeTerminalState,
  input: NativeInput,
): boolean {
  if (session.disposed || session.shellExited) return false;
  if (
    input.kind !== "submit" &&
    ghosttyBlocks(session.leafId)?.getMode() === "prompt"
  ) {
    if (
      input.kind === "key" &&
      input.key === Key.C &&
      input.action !== KeyAction.RELEASE &&
      input.mods & Mods.CTRL
    ) {
      return session.writer.enqueue(Uint8Array.of(3), true);
    }
    return false;
  }
  if (
    !session.writer.enqueue(
      {
        byteLength: textEncoder.encode(JSON.stringify(input)).byteLength,
        run: (id) => invoke("pty_native_input", { id, input }),
      },
      input.kind !== "paste" && input.kind !== "submit",
    )
  )
    return false;
  if (
    (input.kind === "key" &&
      input.action !== KeyAction.RELEASE &&
      (input.key === Key.ENTER || input.key === Key.KP_ENTER)) ||
    (input.kind === "paste" && /[\r\n]/.test(input.text))
  )
    session.commandTracked = false;
  return true;
}
