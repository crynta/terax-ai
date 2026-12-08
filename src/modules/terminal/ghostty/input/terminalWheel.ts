/** `WheelEvent.deltaMode` values (the constants are not available in Node). */
const DOM_DELTA_LINE = 1;
const DOM_DELTA_PAGE = 2;

/**
 * A browser event can carry any distance (a synthetic 2000 px, an inertial
 * flick), but a program on the other side of the PTY has to read every report
 * or arrow it is sent. Excess beyond this is dropped, never queued.
 */
export const MAX_WHEEL_REPORTS_PER_EVENT = 10;

/**
 * A wheel report is a notch, not a row: the program scrolls a few lines for
 * each (vim and Neovim three, tmux more). One report per three lines of motion
 * keeps the content under the finger; a report per line would run it away.
 */
export const LINES_PER_WHEEL_REPORT = 3;

export const DEFAULT_SCROLL_SPEED = 1;
export const MIN_SCROLL_SPEED = 0.1;
export const MAX_SCROLL_SPEED = 10;

export function clampScrollSpeed(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value))
    return DEFAULT_SCROLL_SPEED;
  const clamped = Math.min(MAX_SCROLL_SPEED, Math.max(MIN_SCROLL_SPEED, value));
  return Math.round(clamped * 100) / 100;
}

/**
 * Signed distance in text lines (positive scrolls toward newer output) that a
 * wheel event asks for, scaled by the scroll speed preference. Non-finite
 * input counts as no motion.
 */
export function wheelLines(
  deltaY: number,
  deltaMode: number,
  cellHeight: number,
  rows: number,
  speed: number,
): number {
  if (!Number.isFinite(deltaY) || !Number.isFinite(speed)) return 0;
  const lines =
    deltaMode === DOM_DELTA_LINE
      ? deltaY
      : deltaMode === DOM_DELTA_PAGE
        ? deltaY * rows
        : deltaY / Math.max(1, cellHeight);
  return lines * speed;
}

/** What one line of motion is worth on the route: a fraction of a report. */
export function wheelUnits(route: WheelRoute, lines: number): number {
  return route === "report" ? lines / LINES_PER_WHEEL_REPORT : lines;
}

export type WheelRoute =
  /** Mouse wheel reports to an application that tracks the mouse. */
  | "report"
  /** Cursor keys: xterm's alternate scroll mode (DEC 1007) on the alternate screen. */
  | "arrows"
  /** The terminal's own scrollback. */
  | "scrollback";

export type WheelState = {
  readonly mouseTracking: boolean;
  readonly shiftKey: boolean;
  readonly alternateScreen: boolean;
  /** DEC private mode 1007. */
  readonly alternateScroll: boolean;
};

/**
 * Shift hands the wheel back to the terminal, as for selection: it bypasses
 * mouse tracking and then follows the same rules as an application that does
 * not track the mouse. The alternate screen has no scrollback, so with
 * alternate scroll on the wheel becomes cursor keys there and otherwise has
 * nothing to scroll.
 */
export function wheelRoute(state: WheelState): WheelRoute {
  if (state.mouseTracking && !state.shiftKey) return "report";
  if (state.alternateScreen && state.alternateScroll) return "arrows";
  return "scrollback";
}

/**
 * Turns fractional line motion into whole lines. The remainder survives
 * between events (trackpads send many tiny ones), is dropped when the
 * direction reverses (a quick back-flick must not first pay off the old
 * motion) or the route changes, and never grows past a line.
 */
export class WheelAccumulator {
  private remainder = 0;
  private route: WheelRoute | null = null;

  push(route: WheelRoute, lines: number, maxLines = Infinity): number {
    if (route !== this.route) {
      this.route = route;
      this.remainder = 0;
    }
    if (!Number.isFinite(lines) || lines === 0) return 0;
    if (Math.sign(lines) !== Math.sign(this.remainder)) this.remainder = 0;
    this.remainder += lines;
    const whole = Math.trunc(this.remainder) || 0;
    this.remainder -= whole;
    return Math.max(-maxLines, Math.min(maxLines, whole));
  }

  reset(): void {
    this.remainder = 0;
    this.route = null;
  }
}

export function cursorKeySequence(
  direction: "up" | "down",
  applicationCursorKeys: boolean,
): string {
  const final = direction === "up" ? "A" : "B";
  return applicationCursorKeys ? `\x1bO${final}` : `\x1b[${final}`;
}

const mouseEncoder = new TextEncoder();

export type MouseEncoding = {
  /** DEC 1006: SGR reports. */
  readonly sgr: boolean;
  /** DEC 1005: UTF-8 coordinates. */
  readonly utf8: boolean;
};

/** One xterm mouse report; `button` already carries the modifier bits. */
export function encodeMouseReport(
  report: {
    readonly button: number;
    readonly modifiers: number;
    readonly col: number;
    readonly row: number;
    readonly release: boolean;
  },
  encoding: MouseEncoding,
): Uint8Array {
  const { button, modifiers, col, row, release } = report;
  if (encoding.sgr)
    return mouseEncoder.encode(
      `\x1b[<${button};${col};${row}${release ? "m" : "M"}`,
    );
  const legacyButton = release ? 3 + modifiers : button;
  const limit = encoding.utf8 ? 2047 : 255;
  const bytes = [
    27,
    91,
    77,
    legacyButton + 32,
    Math.min(limit, col + 32),
    Math.min(limit, row + 32),
  ];
  return encoding.utf8
    ? mouseEncoder.encode(String.fromCharCode(...bytes))
    : Uint8Array.from(bytes);
}

export type ProgramWheelModel = {
  readonly cols: number;
  readonly rows: number;
  modes(): {
    readonly mouseTracking: boolean;
    readonly alternateScreen: boolean;
  };
  mode(mode: number): boolean;
};

/**
 * How a wheel without a pointer (a phone) reaches the program, or null when
 * it would move the terminal's own scrollback, which such a viewer scrolls
 * itself. A full-screen program owns its viewport, so it scrolls for every
 * viewer at once.
 */
export function programWheelRoute(
  model: ProgramWheelModel,
): "report" | "arrows" | null {
  const modes = model.modes();
  const route = wheelRoute({
    mouseTracking: modes.mouseTracking,
    shiftKey: false,
    alternateScreen: modes.alternateScreen,
    alternateScroll: modes.alternateScreen && model.mode(1007),
  });
  return route === "scrollback" ? null : route;
}

/**
 * The bytes for `steps` wheel steps (reports or lines, by route; positive
 * toward newer output), at most `MAX_WHEEL_REPORTS_PER_EVENT`. Reports point
 * at the upper middle of the grid, away from a prompt drawn at the bottom.
 */
export function programWheelInput(
  model: ProgramWheelModel,
  steps: number,
): Uint8Array | null {
  const route = programWheelRoute(model);
  const times = Number.isFinite(steps)
    ? Math.min(MAX_WHEEL_REPORTS_PER_EVENT, Math.abs(Math.trunc(steps)))
    : 0;
  if (route === null || times === 0) return null;
  const up = steps < 0;
  if (route === "arrows")
    return mouseEncoder.encode(
      cursorKeySequence(up ? "up" : "down", model.mode(1)).repeat(times),
    );
  const report = encodeMouseReport(
    {
      button: up ? 64 : 65,
      modifiers: 0,
      col: Math.max(1, Math.ceil(model.cols / 2)),
      row: Math.max(1, Math.ceil(model.rows / 3)),
      release: false,
    },
    { sgr: model.mode(1006), utf8: model.mode(1005) },
  );
  const bytes = new Uint8Array(report.length * times);
  for (let index = 0; index < times; index++)
    bytes.set(report, index * report.length);
  return bytes;
}
