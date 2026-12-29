import { extendedSymbolsPending } from "@/core/fonts";
import {
  BuiltinGlyphRenderer,
  builtinGlyphPending,
  builtinGlyphSpec,
  isBuiltinGlyph,
} from "./BuiltinGlyphs";
import { hasIntrinsicColor, readGlyph } from "./glyphColor";
import {
  drawGlyph,
  isExtendedSymbol,
  layoutGlyph,
  placeGlyph,
} from "./GlyphPlacement";
import { fontCss, type TerminalFontMetrics } from "./terminalVisuals";

const RASTER_SIZE = 256;
const GLYPH_PADDING = 2;
const CLEAR_MARGIN = 8;

export const GLYPH_STYLE_BOLD = 1;
export const GLYPH_STYLE_ITALIC = 2;

const EMPTY_GLYPH: RasterizedGlyph = {
  width: 1,
  height: 1,
  bearingX: 0,
  bearingY: 0,
  intrinsicColor: false,
  exact: false,
  pixels: new Uint8Array(1),
};

export type RasterizedGlyph = {
  readonly width: number;
  readonly height: number;
  /** Offset of the bitmap's top-left from the cell's top-left, device pixels. */
  readonly bearingX: number;
  readonly bearingY: number;
  readonly intrinsicColor: boolean;
  /**
   * The coverage is final: procedurally drawn cell shapes whose partial values
   * (shades, anti-aliased edges) are intended, so no text contrast adjustment
   * may reshape them.
   */
  readonly exact: boolean;
  /**
   * `width * height` coverage bytes, or `width * height * 4` RGBA bytes for an
   * intrinsic-colour glyph. Borrowed scratch memory: valid until the next call.
   */
  readonly pixels: Uint8Array;
};

/**
 * Rasterizes single glyphs with the 2D canvas at `font.size * scale`. The
 * canvas is allocated lazily, sized once, and released on `dispose` so an idle
 * atlas holds no bitmap. Only the area the previous glyph touched is cleared,
 * and `context.font` is assigned only when the style changes.
 *
 * Box drawing, blocks, braille and powerline separators skip the font: they are
 * drawn at exactly the cell size with no bearing (see `BuiltinGlyphs.ts`), so
 * neighbouring cells join without gaps, and bold or italic never alters them.
 */
export class GlyphRasterizer {
  #canvas: HTMLCanvasElement | null = null;
  #context: CanvasRenderingContext2D | null = null;
  readonly #fonts: string[];
  #activeStyle = -1;
  #dirtyWidth = RASTER_SIZE;
  #dirtyHeight = RASTER_SIZE;
  readonly #coverage = new Uint8Array(RASTER_SIZE * RASTER_SIZE);
  #builtin: BuiltinGlyphRenderer | null = null;

  constructor(private readonly metrics: TerminalFontMetrics) {
    const font = {
      ...metrics.font,
      size: metrics.font.size * metrics.scale,
    };
    this.#fonts = [0, 1, 2, 3].map((style) =>
      fontCss(
        font,
        (style & GLYPH_STYLE_BOLD) !== 0,
        (style & GLYPH_STYLE_ITALIC) !== 0,
      ),
    );
  }

  get cpuBytes(): number {
    return (
      (this.#canvas ? RASTER_SIZE * RASTER_SIZE * 5 : 0) +
      (this.#builtin?.byteSize ?? 0)
    );
  }

  /** `roomy`: a glyph that may take two cells has its second cell free (see `GlyphPlacement`). */
  rasterize(text: string, style: number, roomy = true): RasterizedGlyph {
    const builtin = this.#rasterizeBuiltin(text);
    if (builtin) return builtin;
    // Until the icon face has loaded the glyph would be a missing-glyph box; the atlas
    // is rebuilt when the face arrives (`TerminalFontSpec.symbols`).
    const codepoint = text.codePointAt(0) ?? 0;
    if (isExtendedSymbol(codepoint) && extendedSymbolsPending()) {
      return EMPTY_GLYPH;
    }
    const context = this.#ensureContext();
    context.clearRect(0, 0, this.#dirtyWidth, this.#dirtyHeight);
    const layout = this.#layout(context, text, style, roomy);
    const { width, height } = layout;
    const draw = () => drawGlyph(context, text, layout);
    draw();
    this.#dirtyWidth = Math.min(RASTER_SIZE, width + CLEAR_MARGIN);
    this.#dirtyHeight = Math.min(RASTER_SIZE, height + CLEAR_MARGIN);

    const { rgba, intrinsicColor } = readGlyph(context, width, height, draw);
    let pixels: Uint8Array;
    if (intrinsicColor) {
      pixels = new Uint8Array(rgba.buffer, rgba.byteOffset, rgba.byteLength);
    } else {
      const count = width * height;
      pixels = this.#coverage.subarray(0, count);
      for (let index = 0, source = 3; index < count; index += 1, source += 4) {
        pixels[index] = rgba[source];
      }
    }
    return {
      width,
      height,
      bearingX: layout.bearingX,
      bearingY: layout.bearingY,
      intrinsicColor,
      exact: layout.exact,
      pixels,
    };
  }

  /** Pack individual glyphs into the existing canvas so WebKit only reads back once. */
  rasterizeRun(
    keys: number[],
    emit: (key: number, glyph: RasterizedGlyph) => boolean,
  ): boolean {
    const context = this.#ensureContext();
    context.clearRect(0, 0, this.#dirtyWidth, this.#dirtyHeight);
    const slots = [];
    let x = 0,
      y = 0,
      width = 0,
      height = 0;
    for (const key of keys) {
      const text = String.fromCharCode(key >> 2);
      const layout = this.#layout(context, text, key, true);
      if (x + layout.width > RASTER_SIZE) {
        y = height;
        x = 0;
      }
      if (y + layout.height > RASTER_SIZE) break;
      slots.push({ key, x, y, layout });
      // Synthetic italics can extend beyond WebKit's measured ink bounds.
      context.save();
      context.beginPath();
      context.rect(x, y, layout.width, layout.height);
      context.clip();
      context.fillText(text, x + layout.penX, y + layout.baselineY);
      context.restore();
      x += layout.width;
      width = Math.max(width, x);
      height = Math.max(height, y + layout.height);
    }
    this.#dirtyWidth = width;
    this.#dirtyHeight = height;
    const rgba = context.getImageData(0, 0, width, height).data;
    if (hasIntrinsicColor(rgba)) return false;
    for (const { key, x, y, layout } of slots) {
      let i = 0;
      for (let row = y; row < y + layout.height; row++) {
        let offset = (row * width + x) * 4 + 3;
        for (let col = 0; col < layout.width; col++, offset += 4)
          this.#coverage[i++] = rgba[offset];
      }
      if (
        !emit(key, {
          ...layout,
          intrinsicColor: false,
          pixels: this.#coverage.subarray(0, i),
        })
      )
        return false;
    }
    return slots.length === keys.length;
  }

  #layout(
    context: CanvasRenderingContext2D,
    text: string,
    style: number,
    roomy: boolean,
  ) {
    const fontStyle = style & (GLYPH_STYLE_BOLD | GLYPH_STYLE_ITALIC);
    if (fontStyle !== this.#activeStyle) {
      context.font = this.#fonts[fontStyle];
      this.#activeStyle = fontStyle;
    }

    const { deviceCellWidth, deviceCellHeight, deviceBaseline } = this.metrics;
    const measurement = context.measureText(text);
    const measure = {
      advance: measurement.width,
      left: measurement.actualBoundingBoxLeft || 0,
      right: measurement.actualBoundingBoxRight || 0,
      ascent: measurement.actualBoundingBoxAscent || 0,
      descent: measurement.actualBoundingBoxDescent || 0,
    };
    const placement = placeGlyph(
      text,
      measure,
      deviceCellWidth,
      deviceCellHeight,
      roomy,
    );
    return layoutGlyph(
      measure,
      placement,
      {
        width: deviceCellWidth,
        height: deviceCellHeight,
        baseline: deviceBaseline,
      },
      GLYPH_PADDING,
      RASTER_SIZE,
    );
  }

  /** A procedurally drawn cell-sized glyph, or null when `text` is not one. */
  #rasterizeBuiltin(text: string): RasterizedGlyph | null {
    const codepoint = text.codePointAt(0) ?? 0;
    if (!isBuiltinGlyph(codepoint)) return null;
    if (text.length !== (codepoint > 0xffff ? 2 : 1)) return null;
    // Blank until the drawing code has loaded; the atlas is rebuilt when it does.
    if (builtinGlyphPending(codepoint)) return EMPTY_GLYPH;
    this.#builtin ??= new BuiltinGlyphRenderer(builtinGlyphSpec(this.metrics));
    const pixels = this.#builtin.render(codepoint);
    if (!pixels) return null;
    return {
      width: this.#builtin.spec.width,
      height: this.#builtin.spec.height,
      bearingX: 0,
      bearingY: 0,
      intrinsicColor: false,
      exact: true,
      pixels,
    };
  }

  dispose(): void {
    if (this.#canvas) {
      this.#canvas.width = 1;
      this.#canvas.height = 1;
    }
    this.#canvas = null;
    this.#context = null;
    this.#builtin = null;
    this.#activeStyle = -1;
  }

  #ensureContext(): CanvasRenderingContext2D {
    if (this.#context) return this.#context;
    const canvas = document.createElement("canvas");
    canvas.width = RASTER_SIZE;
    canvas.height = RASTER_SIZE;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) throw new Error("Glyph rasterization is unavailable");
    context.textAlign = "left";
    context.textBaseline = "alphabetic";
    context.fillStyle = "white";
    this.#canvas = canvas;
    this.#context = context;
    this.#activeStyle = -1;
    this.#dirtyWidth = RASTER_SIZE;
    this.#dirtyHeight = RASTER_SIZE;
    return context;
  }
}
