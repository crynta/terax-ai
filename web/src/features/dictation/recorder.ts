import { commands as app } from "@/core/bindings";
import { commands } from "@/core/chatBindings";
import { writeClipboardText } from "@/core/textClipboard";
import { createSignal } from "solid-js";
import { createDictation, type View } from "./lib/dictation";
import { loudness, wav } from "./lib/pieces";
import { openMicrophone } from "./microphone";

const [view, setView] = createSignal<View>({ is: "idle" });
export { view };

const listeners = new Set<(level: number) => void>();

/** How loud it is, 0 to 1, for the bars. Drawn without the framework. */
export function onLevel(listener: (level: number) => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** One recording at a time for the whole window. */
export const dictation = createDictation({
  claude: {
    start: (pty) => app.voiceKeyStart(pty),
    stop: () => app.voiceKeyStop(),
    ended: () => app.voiceKeyEnded(),
  },
  status: () => commands.aiVoiceStatus(),
  microphone: (on) =>
    openMicrophone({
      lost: on.lost,
      frame(samples) {
        const decibels = 20 * Math.log10(loudness(samples) || 1e-6);
        const level = Math.max(0, Math.min(1, (decibels + 55) / 40));
        for (const listener of listeners) listener(level);
        on.frame(samples);
      },
    }),
  transcribe: (provider, samples) =>
    commands.aiTranscribeVoice(provider, "audio/wav", wav(samples)),
  copy: (text) => writeClipboardText(text),
  show: setView,
});

export const speaking = () =>
  view().is === "recording" || view().is === "opening";
