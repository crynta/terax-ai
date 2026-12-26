import { CellFlags } from "@terax/ghostty-core/protocol";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  hasIntrinsicColor,
  WebGlGlyphAtlas,
} from "../../../ghostty/webgl/WebGlGlyphAtlas";

afterEach(() => vi.unstubAllGlobals());

describe("hasIntrinsicColor", () => {
  it("keeps monochrome antialiasing in the compact coverage atlas", () => {
    expect(
      hasIntrinsicColor(
        new Uint8ClampedArray([
          255, 255, 255, 255, 255, 255, 255, 128, 0, 0, 0, 0,
        ]),
      ),
    ).toBe(false);
  });

  it("routes color glyphs to the RGBA atlas", () => {
    expect(
      hasIntrinsicColor(
        new Uint8ClampedArray([255, 202, 40, 255, 255, 255, 255, 128]),
      ),
    ).toBe(true);
  });

  it("preserves intrinsically gray emoji pixels", () => {
    expect(hasIntrinsicColor(new Uint8ClampedArray([96, 96, 96, 255]))).toBe(
      true,
    );
  });

  it("ignores transparent RGB residue", () => {
    expect(hasIntrinsicColor(new Uint8ClampedArray([255, 0, 100, 0]))).toBe(
      false,
    );
  });
});

describe("WebGlGlyphAtlas uploads", () => {
  it("uploads dirty rows directly from the retained atlas without repacking", () => {
    const texSubImage2D = vi.fn();
    const pixelStorei = vi.fn();
    const gl = createWebGlHarness(texSubImage2D, pixelStorei);
    const atlas = new WebGlGlyphAtlas(gl, METRICS, 1);

    atlas.glyph(65, null, 0);
    atlas.glyph(66, null, 0);
    atlas.bindAndUpload();

    expect(texSubImage2D).toHaveBeenCalledOnce();
    expect(texSubImage2D.mock.calls[0][8]).toBeInstanceOf(Uint8Array);
    expect((texSubImage2D.mock.calls[0][8] as Uint8Array).byteLength).toBe(
      1_048_576,
    );
    expect(pixelStorei).toHaveBeenCalledWith(gl.UNPACK_ROW_LENGTH, 1_024);
    expect(pixelStorei).toHaveBeenCalledWith(gl.UNPACK_ROW_LENGTH, 0);
    expect(atlas.uploadCount).toBe(1);
    expect(atlas.uploadedBytes).toBeGreaterThan(0);
    atlas.dispose();
  });
});

describe("WebGlGlyphAtlas procedural glyphs", () => {
  it("keeps font fallback styles separate after lazy glyph loading fails", async () => {
    vi.resetModules();
    vi.doMock("../../../ghostty/gpu/builtin/legacyComputing", () => {
      throw new Error("chunk missing");
    });
    try {
      const { WebGlGlyphAtlas: FreshAtlas } = await import(
        "../../../ghostty/webgl/WebGlGlyphAtlas"
      );
      const { loadLazyBuiltin } = await import(
        "../../../ghostty/gpu/builtin/lazyGlyphs"
      );
      const fillText = vi.fn();
      const gl = createWebGlHarness(vi.fn(), vi.fn(), fillText);
      const atlas = new FreshAtlas(gl, METRICS, 1);
      atlas.glyph(0x1fb00, null, 0);
      expect(fillText).not.toHaveBeenCalled();
      await loadLazyBuiltin();
      const styles = [
        0,
        CellFlags.BOLD,
        CellFlags.ITALIC,
        CellFlags.BOLD | CellFlags.ITALIC,
      ];
      const entries = styles.map((style) => atlas.glyph(0x1fb00, null, style));
      expect(new Set(entries).size).toBe(4);
      expect(fillText).toHaveBeenCalledTimes(4);
      for (const [index, style] of styles.entries()) {
        expect(atlas.glyph(0x1fb00, null, style)).toBe(entries[index]);
      }
      expect(fillText).toHaveBeenCalledTimes(4);
      atlas.dispose();
    } finally {
      vi.doUnmock("../../../ghostty/gpu/builtin/legacyComputing");
      vi.resetModules();
    }
  });

  it("draws box characters at the cell size with no bearing and ignores styles", () => {
    const fillText = vi.fn();
    const gl = createWebGlHarness(vi.fn(), vi.fn(), fillText);
    const atlas = new WebGlGlyphAtlas(gl, METRICS, 1);
    const regular = atlas.glyph(0x253c, null, 0);
    const bold = atlas.glyph(0x253c, null, CellFlags.BOLD | CellFlags.ITALIC);
    expect(bold).toBe(regular);
    expect(regular.width).toBe(METRICS.deviceCellWidth);
    expect(regular.height).toBe(METRICS.deviceCellHeight);
    expect(regular.originOffsetX).toBe(0);
    expect(regular.originOffsetY).toBe(0);
    expect(regular.intrinsicColor).toBe(false);
    expect(regular.uvMaxX - regular.uvMinX).toBeCloseTo(8 / 1_024, 9);
    expect(regular.uvMaxY - regular.uvMinY).toBeCloseTo(16 / 1_024, 9);
    expect(fillText).not.toHaveBeenCalled();
    expect(atlas.glyphCount).toBe(1);
    // Text and combined sequences still come from the font.
    atlas.glyph(65, null, 0);
    atlas.glyph(0x253c, "\u253c\u0301", 0);
    expect(fillText).toHaveBeenCalledTimes(2);
    atlas.bindAndUpload();
    expect(atlas.uploadedBytes).toBeGreaterThan(0);
    atlas.dispose();
  });

  it("stores the shared mask in the coverage atlas at its allocated rectangle", () => {
    const texSubImage2D = vi.fn();
    const gl = createWebGlHarness(texSubImage2D, vi.fn());
    const atlas = new WebGlGlyphAtlas(gl, METRICS, 1);
    const glyph = atlas.glyph(0x2588, null, 0);
    atlas.bindAndUpload();
    const [, , x, y, width, height, , , pixels] = texSubImage2D.mock.calls[0];
    expect(x).toBe(glyph.uvMinX * 1_024);
    expect(y).toBe(glyph.uvMinY * 1_024);
    expect(width).toBeGreaterThanOrEqual(8);
    expect(height).toBeGreaterThanOrEqual(16);
    const atlasPixels = pixels as Uint8Array;
    // Every pixel of the full block is full coverage.
    for (let row = 0; row < 16; row += 1) {
      for (let column = 0; column < 8; column += 1) {
        expect(atlasPixels[(y + row) * 1_024 + x + column]).toBe(255);
      }
    }
    atlas.dispose();
  });
});

describe("WebGlGlyphAtlas neighbour-aware glyphs", () => {
  it("keeps a constrained and a roomy form of a glyph that may take two cells", () => {
    const fillText = vi.fn();
    const gl = createWebGlHarness(vi.fn(), vi.fn(), fillText);
    const atlas = new WebGlGlyphAtlas(gl, METRICS, 1);
    const roomy = atlas.glyph(0xe718, null, 0, true);
    const constrained = atlas.glyph(0xe718, null, 0, false);
    expect(constrained).not.toBe(roomy);
    expect(atlas.glyph(0xe718, null, 0, true)).toBe(roomy);
    expect(atlas.glyph(0xe718, null, 0, false)).toBe(constrained);
    expect(fillText).toHaveBeenCalledTimes(2);
    atlas.dispose();
  });

  it("shares one entry for glyphs with a single form, whatever the room", () => {
    const gl = createWebGlHarness(vi.fn(), vi.fn());
    const atlas = new WebGlGlyphAtlas(gl, METRICS, 1);
    for (const codepoint of [65, 0xe0a0, 0xe0d6, 0x4e2d]) {
      expect(
        atlas.glyph(codepoint, null, 0, false),
        codepoint.toString(16),
      ).toBe(atlas.glyph(codepoint, null, 0, true));
    }
    atlas.dispose();
  });

  it("does not mix a constrained glyph with a different style", () => {
    const gl = createWebGlHarness(vi.fn(), vi.fn());
    const atlas = new WebGlGlyphAtlas(gl, METRICS, 1);
    const regular = atlas.glyph(0xe718, null, 0, false);
    const bold = atlas.glyph(0xe718, null, CellFlags.BOLD, false);
    expect(bold).not.toBe(regular);
    expect(atlas.glyph(0xe718, null, 0, true)).not.toBe(regular);
    atlas.dispose();
  });
});

function createWebGlHarness(
  texSubImage2D: ReturnType<typeof vi.fn>,
  pixelStorei: ReturnType<typeof vi.fn>,
  fillText: ReturnType<typeof vi.fn> = vi.fn(),
): WebGL2RenderingContext {
  const pixels = new Uint8ClampedArray(12 * 16 * 4);
  for (let offset = 0; offset < pixels.length; offset += 4) {
    pixels[offset] = 255;
    pixels[offset + 1] = 255;
    pixels[offset + 2] = 255;
    pixels[offset + 3] = 255;
  }
  vi.stubGlobal("document", {
    createElement: vi.fn(() => ({
      width: 0,
      height: 0,
      getContext: vi.fn(() => ({
        clearRect: vi.fn(),
        save: vi.fn(),
        restore: vi.fn(),
        translate: vi.fn(),
        scale: vi.fn(),
        beginPath: vi.fn(),
        rect: vi.fn(),
        clip: vi.fn(),
        fillText,
        getImageData: vi.fn(() => ({ data: pixels })),
        measureText: vi.fn(() => ({
          actualBoundingBoxLeft: 0,
          actualBoundingBoxRight: 8,
          actualBoundingBoxAscent: 10,
          actualBoundingBoxDescent: 2,
        })),
        font: "",
        textAlign: "left",
        textBaseline: "alphabetic",
        fillStyle: "white",
      })),
    })),
  });
  return {
    TEXTURE_2D: 1,
    TEXTURE_MIN_FILTER: 2,
    TEXTURE_MAG_FILTER: 3,
    TEXTURE_WRAP_S: 4,
    TEXTURE_WRAP_T: 5,
    LINEAR: 6,
    CLAMP_TO_EDGE: 7,
    UNPACK_ALIGNMENT: 8,
    UNPACK_ROW_LENGTH: 9,
    UNPACK_SKIP_PIXELS: 10,
    UNPACK_SKIP_ROWS: 11,
    R8: 12,
    RED: 13,
    RGBA: 14,
    UNSIGNED_BYTE: 15,
    TEXTURE0: 16,
    TEXTURE1: 17,
    createTexture: vi.fn(() => ({})),
    bindTexture: vi.fn(),
    texParameteri: vi.fn(),
    pixelStorei,
    texImage2D: vi.fn(),
    texSubImage2D,
    activeTexture: vi.fn(),
    deleteTexture: vi.fn(),
  } as unknown as WebGL2RenderingContext;
}

const METRICS = {
  font: {
    family: "monospace",
    size: 14,
    lineHeight: 1.2,
    letterSpacing: 0,
    weight: "400",
  },
  scale: 1,
  deviceCellWidth: 8,
  deviceCellHeight: 16,
  deviceBaseline: 12,
  cellWidth: 8,
  cellHeight: 16,
  baseline: 12,
} as const;
