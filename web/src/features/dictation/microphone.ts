import { IS_MAC } from "@/core/platform";
import type { Microphone } from "./lib/dictation";
import { RATE } from "./lib/pieces";
import worklet from "./microphone.worklet.js?url&no-inline";

/** WebKit on Linux is often built without a microphone. */
export const hasMicrophone = () =>
  !!navigator.mediaDevices?.getUserMedia &&
  typeof AudioWorkletNode === "function";

const REASONS: Record<string, string> = {
  NotAllowedError: IS_MAC
    ? "The microphone is off for Terax in System Settings"
    : "The microphone is off for Terax",
  NotFoundError: "No microphone found",
  NotReadableError: "Another app holds the microphone",
};

export async function openMicrophone(on: {
  frame(samples: Float32Array): void;
  lost(): void;
}): Promise<Microphone> {
  if (!hasMicrophone())
    throw new Error("Terax cannot use a microphone on this system");
  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        channelCount: 1,
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    });
  } catch (error) {
    throw new Error(
      REASONS[(error as DOMException)?.name] ?? "The microphone did not open",
    );
  }
  const [track] = stream.getAudioTracks();
  const context = new AudioContext({ sampleRate: RATE });
  const close = () => {
    for (const track of stream.getTracks()) track.stop();
    void context.close().catch(() => {});
  };
  try {
    await context.audioWorklet.addModule(worklet);
    const node = new AudioWorkletNode(context, "terax-microphone", {
      numberOfOutputs: 0,
      channelCount: 1,
      channelCountMode: "explicit",
    });
    let done: (() => void) | undefined;
    node.port.onmessage = ({ data }: MessageEvent<Float32Array | null>) => {
      if (data) on.frame(data);
      else done?.();
    };
    context.createMediaStreamSource(stream).connect(node);
    // Without permission to play, this promise never settles.
    await Promise.race([
      context.resume(),
      new Promise((resolve) => setTimeout(resolve, 3000)),
    ]);
    if (context.state !== "running")
      throw new Error("The microphone did not open");
    let open = true;
    track.onended = () => {
      if (open) on.lost();
    };
    return {
      async stop() {
        if (!open) return;
        open = false;
        await new Promise<void>((resolve) => {
          done = resolve;
          setTimeout(resolve, 300);
          node.port.postMessage(null);
        });
        close();
      },
    };
  } catch (error) {
    close();
    throw error;
  }
}
