import { expect, it, vi } from "vitest";
import { createVoiceCapture, encodeMonoWav } from "../voiceCapture";

class Recorder {
  state: RecordingState = "inactive";
  mimeType = "audio/webm";
  ondataavailable: ((event: { data: Blob }) => void) | null = null;
  onstop: (() => void) | null = null;
  onerror: (() => void) | null = null;

  start() {
    this.state = "recording";
  }
  stop() {
    this.state = "inactive";
    this.ondataavailable?.({ data: new Blob(["recording"]) });
    this.onstop?.();
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

function fixture() {
  let session = "first";
  const trackStop = vi.fn();
  const stream = {
    getTracks: () => [{ stop: trackStop }],
  } as unknown as MediaStream;
  const recorder = new Recorder();
  const microphone = vi.fn(async () => stream);
  const status = vi.fn(async () => ({
    provider: "groq" as const,
    available: true,
  }));
  const transcribe = vi.fn(async () => "  words  ");
  const result = vi.fn();
  const phase = vi.fn();
  const error = vi.fn();
  const encode = vi.fn(async () => ({ data: "YQ==", mime: "audio/webm" }));
  const capture = createVoiceCapture({
    enabled: () => true,
    session: () => session,
    status,
    microphone,
    recorder: () => recorder as unknown as MediaRecorder,
    transcribe,
    encode,
    result,
    phase,
    error,
  });
  return {
    capture,
    recorder,
    status,
    microphone,
    stream,
    transcribe,
    trackStop,
    result,
    error,
    encode,
    phase,
    setSession(next: string) {
      session = next;
    },
  };
}

it("activates the microphone only on start and uploads only on explicit stop", async () => {
  const f = fixture();
  expect(f.microphone).not.toHaveBeenCalled();
  await f.capture.start();
  await f.capture.start();
  expect(f.microphone).toHaveBeenCalledTimes(1);
  expect(f.transcribe).not.toHaveBeenCalled();
  expect(f.phase).toHaveBeenLastCalledWith("recording");
  f.capture.stop();
  await Promise.resolve();
  await Promise.resolve();
  expect(f.trackStop).toHaveBeenCalledTimes(1);
  expect(f.transcribe).toHaveBeenCalledExactlyOnceWith(
    "groq",
    "audio/webm",
    "YQ==",
  );
  expect(f.result).toHaveBeenCalledExactlyOnceWith("words");
  expect(f.phase).toHaveBeenLastCalledWith("idle");
});

it("releases a late microphone permission grant after disposal", async () => {
  const f = fixture();
  const pending = deferred<MediaStream>();
  f.microphone.mockReturnValue(pending.promise);
  const starting = f.capture.start();
  await Promise.resolve();
  expect(f.microphone).toHaveBeenCalledTimes(1);
  f.capture.cancel();
  pending.resolve(f.stream);
  await starting;
  expect(f.trackStop).toHaveBeenCalledTimes(1);
  expect(f.recorder.state).toBe("inactive");
  expect(f.transcribe).not.toHaveBeenCalled();
});

it("does not open the mic without a configured provider or after a session switch", async () => {
  const f = fixture();
  f.status.mockResolvedValueOnce({ provider: "groq", available: false });
  await f.capture.start();
  expect(f.microphone).not.toHaveBeenCalled();
  expect(f.error).toHaveBeenCalledTimes(1);
  await f.capture.start();
  const encoded = deferred<{ mime: string; data: string }>();
  f.encode.mockReturnValue(encoded.promise);
  f.capture.stop();
  f.setSession("second");
  encoded.resolve({ mime: "audio/webm", data: "YQ==" });
  await Promise.resolve();
  await Promise.resolve();
  expect(f.transcribe).not.toHaveBeenCalled();
  expect(f.result).not.toHaveBeenCalled();
});

it("discards oversized and timed-out recordings before encoding or upload", async () => {
  const f = fixture();
  await f.capture.start();
  f.recorder.ondataavailable?.({
    data: new Blob([new ArrayBuffer(8 * 1024 * 1024 + 1)]),
  });
  expect(f.trackStop).toHaveBeenCalledTimes(1);
  expect(f.error).toHaveBeenCalledTimes(1);
  expect(f.encode).not.toHaveBeenCalled();
  vi.useFakeTimers();
  try {
    await f.capture.start();
    vi.advanceTimersByTime(60_000);
    expect(f.trackStop).toHaveBeenCalledTimes(2);
    expect(f.error).toHaveBeenCalledTimes(2);
    expect(f.encode).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});

it("preserves a mono PCM WAV header and clips sample values", async () => {
  const wav = encodeMonoWav(new Float32Array([-2, 0, 2]), 16_000);
  const view = new DataView(await wav.arrayBuffer());
  expect(wav.type).toBe("audio/wav");
  expect(view.getUint32(24, true)).toBe(16_000);
  expect(view.getUint16(22, true)).toBe(1);
  expect(view.getUint32(40, true)).toBe(6);
  expect(view.getInt16(44, true)).toBe(-32768);
  expect(view.getInt16(46, true)).toBe(0);
  expect(view.getInt16(48, true)).toBe(32767);
});
