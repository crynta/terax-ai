import { commands } from "@/core/chatBindings";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { Mic01Icon } from "@hugeicons/core-free-icons";
import { createEffect, createSignal, onCleanup } from "solid-js";
import {
  createMediaRecorder,
  createVoiceCapture,
  encodeVoice,
  type VoicePhase,
} from "./voiceCapture";

export default function VoiceInput(props: {
  sessionId: string | null;
  enabled: boolean;
  onResult(text: string): void;
  onError(error: unknown): void;
}) {
  const [phase, setPhase] = createSignal<VoicePhase>("idle");
  const supported =
    typeof navigator !== "undefined" &&
    Boolean(navigator.mediaDevices?.getUserMedia) &&
    typeof MediaRecorder !== "undefined";
  const capture = createVoiceCapture({
    session: () => props.sessionId,
    enabled: () => props.enabled,
    status: commands.aiVoiceStatus,
    microphone: () =>
      navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } }),
    recorder: createMediaRecorder,
    encode: encodeVoice,
    transcribe: commands.aiTranscribeVoice,
    phase: setPhase,
    result: (text) => props.onResult(text),
    error: (error) => props.onError(error),
  });
  createEffect(
    () => [props.sessionId, props.enabled] as const,
    (_, previous) => {
      if (previous) capture.cancel();
    },
  );
  onCleanup(capture.cancel);
  if (!supported) return null;

  const recording = () => phase() === "recording";
  const busy = () => phase() === "checking" || phase() === "transcribing";
  const title = () =>
    recording()
      ? "Stop recording"
      : phase() === "transcribing"
        ? "Transcribing"
        : phase() === "checking"
          ? "Opening microphone"
          : "Record voice";
  return (
    <Button
      type="button"
      size="icon-xs"
      variant="ghost"
      title={title()}
      aria-label={title()}
      aria-pressed={recording() ? "true" : "false"}
      disabled={!props.sessionId || !props.enabled || busy()}
      onClick={() => {
        if (recording()) capture.stop();
        else void capture.start();
      }}
    >
      {recording() ? (
        <span
          aria-hidden="true"
          class="size-2.5 rounded-[2px] bg-destructive"
        />
      ) : busy() ? (
        <Spinner class="size-3" />
      ) : (
        <Icon icon={Mic01Icon} size={13} strokeWidth={1.75} />
      )}
    </Button>
  );
}
