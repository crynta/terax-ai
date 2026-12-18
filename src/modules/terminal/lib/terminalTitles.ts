import { create } from "zustand";

const MAX_STORED_TITLE = 256;
export const TITLE_MIN_INTERVAL_MS = 250;

// Spinner and status glyphs that TUIs (Claude Code, Codex, ...) animate in
// front of their title: braille frames, dingbats, geometric shapes, bullets.
const LEADING_GLYPHS =
  /^(?:[\s•·*←-⇿⌀-⏿■-◿☀-➿⠀-⣿⬀-⯿\p{Extended_Pictographic}]|️)+/u;
const CONTROL = /\p{Cc}/gu;

/** Title text safe to show on a tab, or "" when nothing readable remains. */
export function normalizeTerminalTitle(raw: string): string {
  return Array.from(
    raw.replace(CONTROL, " ").replace(LEADING_GLYPHS, "").replace(/\s+/g, " "),
  )
    .slice(0, MAX_STORED_TITLE)
    .join("")
    .trim();
}

type Timers = {
  now: () => number;
  setTimeout: (fn: () => void, ms: number) => unknown;
  clearTimeout: (handle: unknown) => void;
};

const realTimers: Timers = {
  now: () => Date.now(),
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  clearTimeout: (handle) =>
    clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/**
 * Coalesces one terminal's OSC 0/2 titles. Spinner frames normalize to the
 * same text and publish nothing; real changes publish at most once per
 * `TITLE_MIN_INTERVAL_MS`, the last value winning. A title set while a command
 * runs belongs to that program and is dropped when the command ends, so an
 * exited TUI does not leave its title behind.
 */
export class TerminalTitleTracker {
  private pending: string | null = null;
  private published: string | null = null;
  private lastPublishAt = Number.NEGATIVE_INFINITY;
  private timer: unknown = null;
  private running = false;
  private fromCommand = false;

  constructor(
    private readonly publish: (title: string | null) => void,
    private readonly timers: Timers = realTimers,
  ) {}

  setTitle(raw: string): void {
    const title = normalizeTerminalTitle(raw);
    this.fromCommand = this.running && title !== "";
    this.schedule(title || null);
  }

  setRunning(running: boolean): void {
    const ended = this.running && !running;
    this.running = running;
    if (ended && this.fromCommand) {
      this.fromCommand = false;
      this.schedule(null);
    }
  }

  /** Drops all state and withdraws a published title (respawn, dispose). */
  reset(): void {
    if (this.timer !== null) this.timers.clearTimeout(this.timer);
    this.timer = null;
    this.pending = null;
    this.running = false;
    this.fromCommand = false;
    if (this.published !== null) this.publish(null);
    this.published = null;
  }

  private schedule(title: string | null): void {
    this.pending = title;
    if (this.timer !== null) return;
    const wait = this.lastPublishAt + TITLE_MIN_INTERVAL_MS - this.timers.now();
    if (wait <= 0) {
      this.flush();
      return;
    }
    this.timer = this.timers.setTimeout(() => {
      this.timer = null;
      this.flush();
    }, wait);
  }

  private flush(): void {
    if (this.pending === this.published) return;
    this.published = this.pending;
    this.lastPublishAt = this.timers.now();
    this.publish(this.published);
  }
}

type TerminalTitleStore = {
  titles: Record<number, string>;
  setTitle: (leafId: number, title: string | null) => void;
};

/** Program-set titles by leaf. Kept out of tab state so title changes only
 *  re-render the tab labels, not the whole workspace. */
export const useTerminalTitleStore = create<TerminalTitleStore>((set) => ({
  titles: {},
  setTitle: (leafId, title) =>
    set((s) => {
      if (title === null) {
        if (!(leafId in s.titles)) return s;
        const titles = { ...s.titles };
        delete titles[leafId];
        return { titles };
      }
      if (s.titles[leafId] === title) return s;
      return { titles: { ...s.titles, [leafId]: title } };
    }),
}));
