import type { SttProvider, VoiceStatus } from "@/core/chatBindings";

export type VoicePhase = "idle" | "checking" | "recording" | "transcribing";

const MAX_AUDIO_BYTES = 8 * 1024 * 1024;
const MAX_DURATION_MS = 60_000;
const MIME_TYPES = [
  "audio/webm;codecs=opus",
  "audio/webm",
  "audio/ogg;codecs=opus",
  "audio/mp4",
] as const;

type Attempt = {
  session: string;
  stream?: MediaStream;
  recorder?: MediaRecorder;
  timer?: ReturnType<typeof setTimeout>;
  chunks: Blob[];
  bytes: number;
  stopping: boolean;
};

type Dependencies = {
  session(): string | null;
  enabled(): boolean;
  status(): Promise<VoiceStatus>;
  microphone(): Promise<MediaStream>;
  recorder(stream: MediaStream): MediaRecorder;
  encode(
    blob: Blob,
    provider: SttProvider,
  ): Promise<{ mime: string; data: string }>;
  transcribe(
    provider: SttProvider,
    mime: string,
    data: string,
  ): Promise<string>;
  phase(phase: VoicePhase): void;
  result(text: string): void;
  error(error: unknown): void;
};

export function createVoiceCapture(deps: Dependencies) {
  let attempt: Attempt | undefined;
  const current = (item: Attempt) =>
    attempt === item && deps.enabled() && deps.session() === item.session;
  const stopTracks = (stream: MediaStream | undefined) => {
    for (const track of stream?.getTracks() ?? []) track.stop();
  };
  const cancel = () => {
    const item = attempt;
    if (!item) return;
    attempt = undefined;
    clearTimeout(item.timer);
    const recorder = item.recorder;
    if (recorder) {
      recorder.ondataavailable = null;
      recorder.onstop = null;
      recorder.onerror = null;
      if (recorder.state !== "inactive") recorder.stop();
    }
    stopTracks(item.stream);
    item.chunks = [];
    deps.phase("idle");
  };
  const fail = (item: Attempt, error: unknown) => {
    if (!current(item)) return;
    cancel();
    deps.error(error);
  };

  const transcribe = async (item: Attempt, provider: SttProvider) => {
    clearTimeout(item.timer);
    stopTracks(item.stream);
    item.stream = undefined;
    const recorder = item.recorder;
    item.recorder = undefined;
    if (!current(item)) return;
    const blob = new Blob(item.chunks, { type: recorder?.mimeType });
    item.chunks = [];
    if (blob.size === 0) {
      cancel();
      return;
    }
    deps.phase("transcribing");
    try {
      const { data, mime } = await deps.encode(blob, provider);
      if (!current(item)) return;
      const text = (await deps.transcribe(provider, mime, data)).trim();
      if (current(item) && text) deps.result(text);
    } catch (error) {
      fail(item, error);
    } finally {
      if (attempt === item) cancel();
    }
  };

  const start = async () => {
    const session = deps.session();
    if (!session || attempt || !deps.enabled()) return;
    const item: Attempt = { session, chunks: [], bytes: 0, stopping: false };
    attempt = item;
    deps.phase("checking");
    try {
      const { provider, available } = await deps.status();
      if (!current(item)) return;
      if (!available)
        throw new Error("Configure a voice provider API key in settings.");
      let stream: MediaStream;
      try {
        stream = await deps.microphone();
      } catch {
        throw new Error("Microphone access failed.");
      }
      if (!current(item)) {
        stopTracks(stream);
        return;
      }
      item.stream = stream;
      const recorder = deps.recorder(stream);
      item.recorder = recorder;
      recorder.ondataavailable = (event) => {
        if (!current(item) || !event.data.size) return;
        item.bytes += event.data.size;
        if (item.bytes > MAX_AUDIO_BYTES) {
          fail(item, new Error("Voice recording exceeds the size limit."));
          return;
        }
        item.chunks.push(event.data);
      };
      recorder.onerror = () =>
        fail(item, new Error("Microphone recording failed."));
      recorder.onstop = () => {
        if (item.stopping) void transcribe(item, provider);
        else
          fail(item, new Error("Microphone recording stopped unexpectedly."));
      };
      recorder.start(250);
      item.timer = setTimeout(
        () =>
          fail(
            item,
            new Error("Voice recording reached the one-minute limit."),
          ),
        MAX_DURATION_MS,
      );
      deps.phase("recording");
    } catch (error) {
      fail(item, error);
    }
  };

  return {
    start,
    stop() {
      const item = attempt;
      const recorder = item?.recorder;
      if (item && recorder?.state === "recording" && !item.stopping) {
        item.stopping = true;
        clearTimeout(item.timer);
        recorder.stop();
      }
    },
    cancel,
  };
}

export function createMediaRecorder(stream: MediaStream): MediaRecorder {
  const mimeType = MIME_TYPES.find((mime) =>
    MediaRecorder.isTypeSupported(mime),
  );
  return new MediaRecorder(stream, mimeType ? { mimeType } : undefined);
}

export function encodeMonoWav(samples: Float32Array, sampleRate: number): Blob {
  const length = samples.length * 2;
  if (length + 44 > MAX_AUDIO_BYTES)
    throw new Error("Voice recording exceeds the size limit.");
  const buffer = new ArrayBuffer(44 + length);
  const view = new DataView(buffer);
  const label = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i++)
      view.setUint8(offset + i, text.charCodeAt(i));
  };
  label(0, "RIFF");
  view.setUint32(4, 36 + length, true);
  label(8, "WAVE");
  label(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  label(36, "data");
  view.setUint32(40, length, true);
  for (let i = 0; i < samples.length; i++) {
    const sample = Math.max(-1, Math.min(1, samples[i]));
    view.setInt16(
      44 + i * 2,
      sample < 0 ? sample * 0x8000 : sample * 0x7fff,
      true,
    );
  }
  return new Blob([buffer], { type: "audio/wav" });
}

export async function encodeVoice(blob: Blob, provider: SttProvider) {
  if (
    provider === "whispercpp" ||
    !/^(audio\/(mp4|ogg|webm|wav))(;|$)/.test(blob.type)
  ) {
    const context = new OfflineAudioContext(1, 1, 16_000);
    const buffer = await context.decodeAudioData(await blob.arrayBuffer());
    blob = encodeMonoWav(buffer.getChannelData(0), buffer.sampleRate);
  }
  const data = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",", 2)[1] ?? "");
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
  return { mime: blob.type, data };
}
