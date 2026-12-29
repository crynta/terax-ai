import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { VoiceEnd, VoiceStart } from "@/core/bindings";
import { createDictation, type View } from "../../lib/dictation";
import { RATE } from "../../lib/pieces";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

const settle = () => vi.advanceTimersByTimeAsync(0);

function setup(provider: "groq" | "apple" = "groq") {
  const views: View[] = [];
  let on!: { frame(samples: Float32Array): void; lost(): void };
  const off = vi.fn(async () => {});
  const status = vi.fn(
    async (): Promise<{ provider: "groq" | "apple"; problem?: string }> => ({
      provider,
    }),
  );
  const microphone = vi.fn(async (handlers: typeof on) => {
    on = handlers;
    return { stop: off };
  });
  let count = 0;
  const transcribe = vi.fn(async () => ` words\n${++count} `);
  const copy = vi.fn(async () => {});
  const target = vi.fn((_text: string) => true);
  let end!: (why: VoiceEnd) => void;
  const claude = {
    start: vi.fn(
      async (_pty: number): Promise<VoiceStart> => ({ kind: "listening" }),
    ),
    stop: vi.fn(async () => {}),
    ended: vi.fn(
      () =>
        new Promise<VoiceEnd>((resolve) => {
          end = resolve;
        }),
    ),
  };
  const dictation = createDictation({
    claude,
    status,
    microphone,
    transcribe,
    copy,
    show: (view) => views.push(view),
  });
  return {
    dictation,
    claude,
    async end(why: VoiceEnd) {
      end(why);
      await settle();
    },
    async terminal() {
      dictation.toggle(() => ({ write: target, pty: 7 }));
      await settle();
    },
    status,
    microphone,
    transcribe,
    copy,
    target,
    off,
    view: () => views.at(-1),
    lost: () => on.lost(),
    async start() {
      dictation.toggle(() => ({ write: target }));
      await settle();
    },
    async press() {
      dictation.toggle(() => ({ write: target }));
      await settle();
    },
    async speak(seconds: number, level = 0.1) {
      for (let at = 0; at < seconds * 20; at++)
        on.frame(new Float32Array(RATE / 20).fill(level));
      await vi.advanceTimersByTimeAsync(seconds * 1000);
    },
  };
}

it("writes what was said into the place where it began, on one line", async () => {
  const t = setup();
  await t.start();
  expect(t.view()).toMatchObject({ is: "recording" });
  await t.speak(5);
  await t.press();
  expect(t.off).toHaveBeenCalledOnce();
  expect(t.target.mock.calls).toEqual([["words 1"]]);
  expect(t.view()).toEqual({ is: "idle" });
});

it("writes long speech piece by piece and in order", async () => {
  const t = setup();
  await t.start();
  for (let at = 0; at < 30; at++) {
    await t.speak(20);
    await t.speak(1, 0);
  }
  expect(t.transcribe.mock.calls.length).toBeGreaterThan(20);
  expect(t.target).not.toHaveBeenCalled();
  await t.speak(1);
  await t.press();
  const [[text]] = t.target.mock.calls;
  const numbers = text.match(/\d+/g)?.map(Number) ?? [];
  expect(numbers).toEqual([...numbers].sort((a, b) => a - b));
  expect(numbers).toHaveLength(t.transcribe.mock.calls.length);
});

it("keeps a recording that could not be written and tries again", async () => {
  const t = setup();
  await t.start();
  await t.speak(5);
  t.transcribe.mockRejectedValueOnce(new Error("Offline"));
  await t.press();
  expect(t.view()).toEqual({ is: "failed", why: "Offline" });
  expect(t.target).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(3_600_000);
  await t.press();
  expect(t.target).toHaveBeenCalledWith("words 1");
});

it("goes on recording when a piece fails and catches up later", async () => {
  const t = setup();
  await t.start();
  t.transcribe.mockRejectedValueOnce(new Error("Offline"));
  await t.speak(21);
  await t.speak(1, 0);
  expect(t.view()).toMatchObject({ is: "recording" });
  await t.speak(5);
  await t.press();
  expect(t.target).toHaveBeenCalledWith("words 1 words 2");
});

it("asks for the service again before a new try", async () => {
  const t = setup();
  await t.start();
  await t.speak(5);
  t.status.mockResolvedValueOnce({ provider: "groq", problem: "No key" });
  await t.press();
  expect(t.view()).toEqual({ is: "failed", why: "No key" });
  t.status.mockResolvedValue({ provider: "apple" });
  t.dictation.again();
  await settle();
  expect(t.transcribe).toHaveBeenCalledWith("apple", expect.any(Int16Array));
});

it("copies the words when their place is gone", async () => {
  const t = setup();
  t.target.mockReturnValue(false);
  await t.start();
  await t.speak(5);
  await t.press();
  expect(t.copy).toHaveBeenCalledWith("words 1");
  expect(t.view()).toMatchObject({ is: "note" });
});

it("keeps the words when even the clipboard fails", async () => {
  const t = setup();
  t.target.mockReturnValue(false);
  t.copy.mockRejectedValueOnce(new Error("Busy"));
  await t.start();
  await t.speak(5);
  await t.press();
  expect(t.view()).toEqual({ is: "failed", why: "Busy" });
  t.target.mockReturnValue(true);
  await t.press();
  expect(t.transcribe).toHaveBeenCalledOnce();
  expect(t.target).toHaveBeenLastCalledWith("words 1");
});

it("turns the microphone off on cancel and can still bring the words back", async () => {
  const t = setup();
  await t.start();
  await t.speak(30);
  t.dictation.cancel();
  await settle();
  expect(t.off).toHaveBeenCalledOnce();
  expect(t.view()).toEqual({ is: "canceled" });
  const sent = t.transcribe.mock.calls.length;
  await vi.advanceTimersByTimeAsync(2_000);
  expect(t.transcribe).toHaveBeenCalledTimes(sent);
  t.dictation.again();
  await settle();
  expect(t.target).toHaveBeenCalledOnce();
});

it("forgets a canceled recording after a moment", async () => {
  const t = setup();
  await t.start();
  await t.speak(5);
  t.dictation.cancel();
  await vi.advanceTimersByTimeAsync(9_000);
  expect(t.view()).toEqual({ is: "idle" });
  t.dictation.again();
  await settle();
  expect(t.transcribe).not.toHaveBeenCalled();
});

it("writes what it has when the microphone goes away", async () => {
  const t = setup();
  await t.start();
  await t.speak(5);
  t.lost();
  await settle();
  expect(t.target).toHaveBeenCalledWith("words 1");
});

it("says so when nobody spoke, and never opens a microphone without a service", async () => {
  const t = setup();
  await t.start();
  await t.speak(5, 0);
  await t.press();
  expect(t.transcribe).not.toHaveBeenCalled();
  expect(t.view()).toMatchObject({ is: "note" });
  t.status.mockResolvedValueOnce({ provider: "groq", problem: "No key" });
  await t.press();
  expect(t.microphone).toHaveBeenCalledOnce();
  expect(t.view()).toEqual({ is: "note", text: "No key", settings: true });
});

it("closes a microphone that opens after the person changed their mind", async () => {
  const t = setup();
  let open!: () => void;
  t.microphone.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        open = () => resolve({ stop: t.off });
      }),
  );
  await t.start();
  await t.press();
  open();
  await settle();
  expect(t.off).toHaveBeenCalledOnce();
  expect(t.view()).toEqual({ is: "idle" });
});

it("lets Claude listen in its terminal and never opens our microphone", async () => {
  const t = setup();
  await t.terminal();
  expect(t.claude.start).toHaveBeenCalledWith(7);
  expect(t.view()).toMatchObject({ is: "claude" });
  await vi.advanceTimersByTimeAsync(300_000);
  await t.terminal();
  expect(t.claude.stop).toHaveBeenCalledOnce();
  expect(t.view()).toEqual({ is: "idle" });
  await t.end("stopped");
  expect(t.view()).toEqual({ is: "idle" });
  expect(t.status).not.toHaveBeenCalled();
  expect(t.microphone).not.toHaveBeenCalled();
});

it("stops Claude from any place and starts anew after that", async () => {
  const t = setup();
  await t.terminal();
  await t.press();
  expect(t.claude.stop).toHaveBeenCalledOnce();
  await t.press();
  expect(t.view()).toMatchObject({ is: "recording" });
});

it.each([
  ["typed", undefined],
  ["closed", undefined],
  ["slept", undefined],
  ["asked", "Claude has a question"],
  ["unheard", "Claude does not listen. Type /voice."],
  ["limit", "Stopped after 10 minutes"],
] as const)("shows that Claude ended by %s", async (why, text) => {
  const t = setup();
  await t.terminal();
  await t.end(why);
  expect(t.view()).toEqual(text ? { is: "note", text } : { is: "idle" });
});

it("says why Claude cannot listen and types nothing", async () => {
  const t = setup();
  t.claude.start.mockResolvedValueOnce({ kind: "note", text: "Voice is off" });
  await t.terminal();
  expect(t.view()).toEqual({ is: "note", text: "Voice is off" });
  expect(t.microphone).not.toHaveBeenCalled();
});

it("listens itself in a terminal without Claude", async () => {
  const t = setup();
  t.claude.start.mockResolvedValueOnce({ kind: "notClaude" });
  await t.terminal();
  await t.speak(5);
  await t.press();
  expect(t.target).toHaveBeenCalledWith("words 1");
});

it("lets go when the person stops before Claude began", async () => {
  const t = setup();
  let begin!: (value: VoiceStart) => void;
  t.claude.start.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        begin = resolve;
      }),
  );
  await t.terminal();
  await t.terminal();
  begin({ kind: "listening" });
  await settle();
  expect(t.claude.stop).toHaveBeenCalledOnce();
  expect(t.view()).toEqual({ is: "idle" });
});
