import type { VoiceEnd, VoiceStart } from "@/core/bindings";
import type { SttProvider } from "@/core/chatBindings";
import { type Cut, createPieces } from "./pieces";
import type { Place, Target } from "./target";

export type View =
  | { is: "idle" }
  | { is: "opening" }
  | { is: "recording"; since: number }
  /** Claude has the microphone, and Terax holds its key. */
  | { is: "claude"; since: number }
  | { is: "writing" }
  /** The recording is still here for a moment. */
  | { is: "canceled" }
  /** The recording stays until it is written or thrown away. */
  | { is: "failed"; why: string }
  | { is: "note"; text: string; settings?: boolean };

export type Microphone = { stop(): Promise<void> };

type Dependencies = {
  claude: {
    start(pty: number): Promise<VoiceStart>;
    stop(): Promise<unknown>;
    ended(): Promise<VoiceEnd>;
  };
  status(): Promise<{ provider: SttProvider; problem?: string | null }>;
  microphone(on: {
    frame(samples: Float32Array): void;
    lost(): void;
  }): Promise<Microphone>;
  transcribe(provider: SttProvider, samples: Int16Array): Promise<string>;
  copy(text: string): Promise<void>;
  show(view: View): void;
};

type Take = {
  target: Target;
  provider?: SttProvider;
  microphone?: Microphone;
  pieces: { audio?: Int16Array; text?: string }[];
  cutter: ReturnType<typeof createPieces>;
  since: number;
  /** Nothing more is recorded. */
  over: boolean;
  running: boolean;
  /** The microphone is off and the last piece is here. */
  closed?: Promise<void>;
};

const LONGEST = 60 * 60_000;
const KEPT = 8_000;
const BRIEF = 4_000;
const WORTH_KEEPING = 3_000;

const SERVICE: Cut = { least: 20, most: 60, pause: 0.7 };
/** Apple's recognizer works best with one stretch of speech at a time. */
const DEVICE: Cut = { least: 1, most: 50, pause: 1 };

const message = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

/** Speech service answers may hold line breaks, and one in a shell runs it. */
const tidy = (text: string) => text.replace(/[\s\p{Cc}]+/gu, " ").trim();

/** The other ways it ends need no word. */
const ENDS: Partial<Record<VoiceEnd, string>> = {
  asked: "Claude has a question",
  unheard: "Claude does not listen. Type /voice.",
  limit: "Stopped after 10 minutes",
};

function written(target: Target, text: string) {
  try {
    return target(text);
  } catch {
    return false;
  }
}

export function createDictation(deps: Dependencies) {
  let take: Take | undefined;
  let view = { is: "idle" } as View;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function show(next: View, forMs?: number) {
    clearTimeout(timer);
    view = next;
    deps.show(next);
    if (forMs) timer = setTimeout(drop, forMs);
  }

  const canceled = () => view.is === "canceled";

  /** Forgets the recording. */
  function drop() {
    const old = take;
    take = undefined;
    void old?.microphone?.stop();
    show({ is: "idle" });
  }

  /** False where no Claude is, and Terax listens itself. */
  async function claude(mine: Take, pty: number) {
    const started = await deps.claude.start(pty);
    if (started.kind === "notClaude") return false;
    if (take !== mine) {
      if (started.kind === "listening") void deps.claude.stop();
      return true;
    }
    if (started.kind === "note") {
      take = undefined;
      show({ is: "note", text: started.text });
      return true;
    }
    show({ is: "claude", since: Date.now() });
    const end = await deps.claude.ended();
    if (take !== mine) return true;
    take = undefined;
    const text = ENDS[end];
    show(text ? { is: "note", text } : { is: "idle" });
    return true;
  }

  async function start({ write: target, pty }: Place) {
    const mine: Take = {
      target,
      pieces: [],
      since: 0,
      over: false,
      running: false,
      cutter: createPieces(
        () => (mine.provider === "apple" ? DEVICE : SERVICE),
        (audio) => {
          mine.pieces.push({ audio });
          if (!mine.over) void write(mine);
        },
      ),
    };
    take = mine;
    show({ is: "opening" });
    try {
      if (pty !== undefined && (await claude(mine, pty))) return;
      if (take !== mine) return;
      const { provider, problem } = await deps.status();
      if (take !== mine) return;
      if (problem) {
        take = undefined;
        show({ is: "note", text: problem, settings: true });
        return;
      }
      mine.provider = provider;
      const microphone = await deps.microphone({
        frame(samples) {
          if (take !== mine || mine.over) return;
          mine.cutter.push(samples);
          if (mine.since && Date.now() - mine.since > LONGEST) void stop();
        },
        lost: () => {
          if (take === mine) void stop();
        },
      });
      if (take !== mine) {
        void microphone.stop();
        return;
      }
      mine.microphone = microphone;
      mine.since = Date.now();
      show({ is: "recording", since: mine.since });
    } catch (error) {
      if (take !== mine) return;
      take = undefined;
      show({ is: "note", text: message(error) });
    }
  }

  async function release(mine: Take) {
    const { microphone } = mine;
    mine.microphone = undefined;
    // The last words are still on their way here.
    await microphone?.stop();
    mine.over = true;
    mine.cutter.end();
  }

  async function stop() {
    const mine = take;
    if (!mine) return;
    if (view.is === "opening") return drop();
    if (view.is !== "recording") return;
    show({ is: "writing" });
    mine.closed = release(mine);
    await mine.closed;
    if (take === mine) await write(mine);
  }

  /** Writes the pieces in order. What fails is kept and tried again. */
  async function write(mine: Take) {
    if (mine.running) return;
    mine.running = true;
    try {
      while (take === mine && !canceled()) {
        const piece = mine.pieces.find((piece) => piece.text === undefined);
        if (!piece?.audio) {
          if (mine.over) await deliver(mine);
          return;
        }
        const { over } = mine;
        try {
          // Asked each time: a new try may follow a new key or service.
          const { provider, problem } = await deps.status();
          if (problem) throw new Error(problem);
          piece.text = tidy(await deps.transcribe(provider, piece.audio));
          piece.audio = undefined;
        } catch (error) {
          if (take !== mine || canceled()) return;
          if (over) return show({ is: "failed", why: message(error) });
          // The next piece or the end of the recording tries it again.
          if (!mine.over) return;
        }
      }
    } finally {
      mine.running = false;
    }
  }

  async function deliver(mine: Take) {
    const text = mine.pieces
      .map((piece) => piece.text)
      .filter(Boolean)
      .join(" ");
    let copied = false;
    if (text && !written(mine.target, text)) {
      try {
        await deps.copy(text);
        copied = true;
      } catch (error) {
        if (take === mine) show({ is: "failed", why: message(error) });
        return;
      }
    }
    if (take !== mine) return;
    take = undefined;
    if (copied) show({ is: "note", text: "Copied to the clipboard" });
    else if (text) show({ is: "idle" });
    else show({ is: "note", text: "Nothing heard" }, BRIEF);
  }

  /** Written or tried again from what was recorded. */
  function again() {
    if (!take || (view.is !== "failed" && view.is !== "canceled")) return;
    const mine = take;
    show({ is: "writing" });
    void mine.closed?.then(() => write(mine));
  }

  return {
    toggle(place: () => Place) {
      if (view.is === "claude") {
        drop();
        void deps.claude.stop();
      } else if (view.is === "recording" || view.is === "opening") void stop();
      else if (view.is === "failed") again();
      else if (view.is !== "writing") {
        if (take) drop();
        void start(place());
      }
    },
    cancel() {
      const mine = take;
      if (!mine || view.is !== "recording") return drop();
      if (Date.now() - mine.since < WORTH_KEEPING) return drop();
      show({ is: "canceled" }, KEPT);
      mine.closed = release(mine);
    },
    again,
    drop,
  };
}
