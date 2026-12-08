/** Share of the remaining distance covered in one 60 Hz frame: about 150 ms to settle. */
const EASE_PER_FRAME = 0.3;
const FRAME_MS = 1000 / 60;
/** Below this many lines left, the rest is taken at once instead of creeping. */
const SETTLE_LINES = 0.05;

/**
 * Lines to move in a frame `dtMs` long when `pending` lines are still to go:
 * an exponential ease-out that does not depend on the display's refresh rate.
 */
export function smoothStep(pending: number, dtMs: number): number {
  if (!Number.isFinite(pending) || pending === 0) return 0;
  if (Math.abs(pending) <= SETTLE_LINES) return pending;
  const frames = Math.min(3, Math.max(0.25, dtMs / FRAME_MS));
  return pending * (1 - (1 - EASE_PER_FRAME) ** frames);
}

export type FrameScheduler = {
  request(callback: (now: number) => void): number;
  cancel(handle: number): void;
};

export const animationFrames: FrameScheduler = {
  request: (callback) => requestAnimationFrame(callback),
  cancel: (handle) => cancelAnimationFrame(handle),
};

/**
 * Scrollback scrolling that glides: wheel and trackpad distance is added to a
 * target and covered over the next frames, whole lines at a time (the grid
 * moves by rows), instead of jumping the full distance on one event. Frames are
 * requested only while there is distance left. `apply` scrolls the model and
 * says whether it moved; at either end of history the rest is dropped.
 */
export class SmoothScroll {
  private pending = 0;
  private carry = 0;
  private handle: number | null = null;
  private lastAt: number | null = null;

  constructor(
    private readonly apply: (lines: number) => boolean,
    private readonly frames: FrameScheduler,
  ) {}

  push(lines: number): void {
    if (!Number.isFinite(lines) || lines === 0) return;
    // Turning around drops what was left in the old direction.
    if (Math.sign(lines) !== Math.sign(this.pending + this.carry)) {
      this.pending = 0;
      this.carry = 0;
    }
    this.pending += lines;
    if (this.handle === null) this.handle = this.frames.request(this.tick);
  }

  /** True while distance is left to cover. */
  get active(): boolean {
    return this.handle !== null;
  }

  reset(): void {
    if (this.handle !== null) this.frames.cancel(this.handle);
    this.handle = null;
    this.pending = 0;
    this.carry = 0;
    this.lastAt = null;
  }

  private readonly tick = (now: number): void => {
    this.handle = null;
    const dt = this.lastAt === null ? FRAME_MS : now - this.lastAt;
    this.lastAt = now;
    const move = smoothStep(this.pending, dt);
    this.pending -= move;
    this.carry += move;
    const whole = Math.trunc(this.carry) || 0;
    this.carry -= whole;
    if (whole !== 0 && !this.apply(whole)) {
      this.reset();
      return;
    }
    if (Math.abs(this.pending) > 0) {
      this.handle = this.frames.request(this.tick);
    } else {
      this.lastAt = null;
    }
  };
}
