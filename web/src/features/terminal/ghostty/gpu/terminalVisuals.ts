import { readTerminalTokens } from "@/app/styles/tokens";
import type { Rgb } from "../core/packedCells";
import { resolveCursorText } from "./cursorText";

export type TerminalFontSpec = {
  readonly family: string;
  readonly size: number;
  readonly lineHeight: number;
  readonly letterSpacing: number;
  readonly weight: string;
  /**
   * Which lazily loaded symbol faces had arrived (`symbolFontEpoch`). Part of every font
   * key, so atlases that rasterized before a face arrived are rebuilt when it does.
   */
  readonly symbols?: number;
};

/**
 * Cell geometry for one font at one device pixel ratio. The device fields are
 * the authoritative integer sizes every renderer draws with; the CSS fields are
 * the same sizes divided by `scale` and are used for fit, hit-testing,
 * selection, links and block overlays.
 */
export type TerminalFontMetrics = {
  readonly font: TerminalFontSpec;
  readonly scale: number;
  readonly deviceCellWidth: number;
  readonly deviceCellHeight: number;
  readonly deviceBaseline: number;
  readonly cellWidth: number;
  readonly cellHeight: number;
  readonly baseline: number;
};

export type RawFontMeasurement = {
  readonly advance: number;
  readonly ascent: number;
  readonly descent: number;
};

export type TerminalGpuTheme = {
  readonly background: Rgb;
  readonly foreground: Rgb;
  readonly cursor: Rgb;
  /** Colour of the character under a block cursor. */
  readonly cursorText: Rgb;
  readonly selection: {
    readonly color: Rgb;
    readonly alpha: number;
  };
  readonly palette: readonly Rgb[];
};

let colorCanvas: HTMLCanvasElement | null = null;
let colorContext: CanvasRenderingContext2D | null = null;
let measureCanvas: HTMLCanvasElement | null = null;

export function devicePixelScale(): number {
  const ratio = typeof window === "undefined" ? 1 : window.devicePixelRatio;
  return Number.isFinite(ratio) && ratio > 0 ? Math.max(1, ratio) : 1;
}

/**
 * Pure derivation of integer device cells from a measurement taken at
 * `font.size * scale`. The epsilon keeps floating-point noise at an exact
 * integer advance from costing a whole extra device pixel.
 */
export function deriveFontMetrics(
  font: TerminalFontSpec,
  scale: number,
  raw: RawFontMeasurement,
): TerminalFontMetrics {
  const deviceCellWidth = Math.max(
    1,
    ceilDevice(raw.advance + font.letterSpacing * scale),
  );
  const measuredHeight = ceilDevice(raw.ascent + raw.descent);
  const deviceCellHeight = Math.max(
    measuredHeight + 2,
    ceilDevice(font.size * scale * font.lineHeight),
  );
  const verticalPadding = Math.max(
    0,
    deviceCellHeight - raw.ascent - raw.descent,
  );
  const deviceBaseline = ceilDevice(verticalPadding / 2 + raw.ascent);
  return {
    font,
    scale,
    deviceCellWidth,
    deviceCellHeight,
    deviceBaseline,
    cellWidth: deviceCellWidth / scale,
    cellHeight: deviceCellHeight / scale,
    baseline: deviceBaseline / scale,
  };
}

/** Fonts must already be loaded; the session awaits `document.fonts` first. */
export function measureTerminalFontSync(
  font: TerminalFontSpec,
  scale = devicePixelScale(),
): TerminalFontMetrics {
  measureCanvas ??= document.createElement("canvas");
  const context = measureCanvas.getContext("2d");
  if (!context) throw new Error("Canvas font measurement is unavailable");
  context.font = fontCss({ ...font, size: font.size * scale }, false, false);
  const sample = context.measureText("M");
  return deriveFontMetrics(font, scale, {
    advance: sample.width,
    ascent: sample.actualBoundingBoxAscent || font.size * scale * 0.8,
    descent: sample.actualBoundingBoxDescent || font.size * scale * 0.2,
  });
}

export async function measureTerminalFont(
  font: TerminalFontSpec,
  scale = devicePixelScale(),
): Promise<TerminalFontMetrics> {
  await document.fonts.load(fontCss(font, false, false)).catch(() => undefined);
  return measureTerminalFontSync(font, scale);
}

/** Metrics for `scale`, reusing `metrics` when it was already measured there. */
export function metricsForScale(
  metrics: TerminalFontMetrics,
  scale: number,
): TerminalFontMetrics {
  return metrics.scale === scale &&
    Number.isInteger(metrics.deviceCellWidth) &&
    Number.isInteger(metrics.deviceCellHeight)
    ? metrics
    : measureTerminalFontSync(metrics.font, scale);
}

/** Same font, same device cells: nothing downstream needs to react. */
export function metricsEqual(
  left: TerminalFontMetrics,
  right: TerminalFontMetrics,
): boolean {
  return (
    left.scale === right.scale &&
    left.deviceCellWidth === right.deviceCellWidth &&
    left.deviceCellHeight === right.deviceCellHeight &&
    left.deviceBaseline === right.deviceBaseline &&
    fontSpecKey(left.font) === fontSpecKey(right.font)
  );
}

export function fontSpecKey(font: TerminalFontSpec): string {
  return [
    font.family,
    font.size,
    font.lineHeight,
    font.letterSpacing,
    font.weight,
    font.symbols ?? 0,
  ].join("|");
}

function ceilDevice(value: number): number {
  return Math.ceil(value - 0.001);
}

export function fontCss(
  font: TerminalFontSpec,
  bold: boolean,
  italic: boolean,
): string {
  const weight = bold ? "700" : font.weight;
  return `${italic ? "italic " : ""}${weight} ${font.size}px ${font.family}`;
}

export function readTerminalGpuTheme(): TerminalGpuTheme {
  const tokens = readTerminalTokens();
  const selection = cssColorToRgba(tokens.selection);
  const background = cssColorToRgb(tokens.background);
  const cursor = cssColorToRgb(tokens.cursor);
  return {
    background,
    foreground: cssColorToRgb(tokens.foreground),
    cursor,
    cursorText: resolveCursorText(
      cursor,
      tokens.cursorAccent ? cssColorToRgb(tokens.cursorAccent) : null,
      background,
    ),
    selection: {
      color: [selection[0], selection[1], selection[2]],
      alpha: selection[3],
    },
    palette: [
      tokens.ansiBlack,
      tokens.ansiRed,
      tokens.ansiGreen,
      tokens.ansiYellow,
      tokens.ansiBlue,
      tokens.ansiMagenta,
      tokens.ansiCyan,
      tokens.ansiWhite,
      tokens.ansiBrightBlack,
      tokens.ansiBrightRed,
      tokens.ansiBrightGreen,
      tokens.ansiBrightYellow,
      tokens.ansiBrightBlue,
      tokens.ansiBrightMagenta,
      tokens.ansiBrightCyan,
      tokens.ansiBrightWhite,
    ].map(cssColorToRgb),
  };
}

export function rgbToInt(color: Rgb): number {
  return (color[0] << 16) | (color[1] << 8) | color[2];
}

export function rgbToCss(color: Rgb): string {
  return `rgb(${color[0]} ${color[1]} ${color[2]})`;
}

function cssColorToRgb(value: string): Rgb {
  const rgba = cssColorToRgba(value);
  return [rgba[0], rgba[1], rgba[2]];
}

const RGB_RE =
  /^rgba?\(\s*([0-9.]+)(?:\s*,\s*|\s+)([0-9.]+)(?:\s*,\s*|\s+)([0-9.]+)(?:\s*(?:,|\/)\s*([0-9.]+)(%?)?)?\s*\)$/;
const HEX_RE = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;

function parseCssColorFast(
  value: string,
): readonly [red: number, green: number, blue: number, alpha: number] | null {
  const trimmed = value.trim();
  const rgb = RGB_RE.exec(trimmed);
  if (rgb) {
    const r = Math.max(0, Math.min(255, Math.round(Number(rgb[1]))));
    const g = Math.max(0, Math.min(255, Math.round(Number(rgb[2]))));
    const b = Math.max(0, Math.min(255, Math.round(Number(rgb[3]))));
    let a = 1;
    if (rgb[4] !== undefined) {
      const parsed = Number(rgb[4]);
      a = rgb[5] === "%" ? parsed / 100 : parsed;
      a = Math.max(0, Math.min(1, a));
    }
    return [r, g, b, a];
  }
  const hex = HEX_RE.exec(trimmed);
  if (hex) {
    const digits = hex[1];
    if (digits.length === 3 || digits.length === 4) {
      const r = Number.parseInt(digits[0] + digits[0], 16);
      const g = Number.parseInt(digits[1] + digits[1], 16);
      const b = Number.parseInt(digits[2] + digits[2], 16);
      const a =
        digits.length === 4
          ? Number.parseInt(digits[3] + digits[3], 16) / 255
          : 1;
      return [r, g, b, a];
    }
    const r = Number.parseInt(digits.slice(0, 2), 16);
    const g = Number.parseInt(digits.slice(2, 4), 16);
    const b = Number.parseInt(digits.slice(4, 6), 16);
    const a =
      digits.length === 8 ? Number.parseInt(digits.slice(6, 8), 16) / 255 : 1;
    return [r, g, b, a];
  }
  return null;
}

function cssColorToRgba(
  value: string,
): readonly [red: number, green: number, blue: number, alpha: number] {
  const fast = parseCssColorFast(value);
  if (fast) return fast;

  if (!colorCanvas) {
    colorCanvas = document.createElement("canvas");
    colorCanvas.width = 1;
    colorCanvas.height = 1;
  }
  colorContext ??= colorCanvas.getContext("2d", { willReadFrequently: true });
  if (!colorContext) throw new Error("Canvas color conversion is unavailable");

  colorContext.clearRect(0, 0, 1, 1);
  colorContext.fillStyle = value;
  colorContext.fillRect(0, 0, 1, 1);
  const pixel = colorContext.getImageData(0, 0, 1, 1).data;
  return [pixel[0], pixel[1], pixel[2], pixel[3] / 255];
}
