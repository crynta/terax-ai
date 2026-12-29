import { describe, expect, it } from "vitest";
import { readGlyph } from "../../../ghostty/gpu/glyphColor";

type Pixel = [number, number, number, number];

/** A canvas whose next drawing depends on the fill, like a real one. */
function canvas(paint: (fill: string) => Pixel[]) {
  let pixels: Pixel[] = [];
  let draws = 0;
  const context = {
    fillStyle: "white",
    clearRect: () => {
      pixels = [];
    },
    getImageData: () => ({ data: new Uint8ClampedArray(pixels.flat()) }),
  };
  const draw = () => {
    draws += 1;
    pixels = paint(context.fillStyle);
  };
  draw();
  const read = readGlyph(
    context as unknown as CanvasRenderingContext2D,
    pixels.length,
    1,
    draw,
  );
  return { ...read, draws, fill: context.fillStyle };
}

describe("readGlyph", () => {
  it("draws ordinary text once", () => {
    const glyph = canvas(() => [
      [255, 255, 255, 255],
      [255, 255, 255, 90],
    ]);
    expect(glyph.intrinsicColor).toBe(false);
    expect(glyph.draws).toBe(1);
  });

  it("keeps the text colour when subpixel smoothing colours the edges", () => {
    const glyph = canvas((fill) =>
      fill === "white"
        ? [
            [255, 170, 85, 240],
            [255, 255, 255, 255],
            [60, 150, 255, 200],
          ]
        : [
            [0, 0, 0, 240],
            [0, 0, 0, 255],
            [0, 0, 0, 200],
          ],
    );
    expect(glyph.intrinsicColor).toBe(false);
    expect([glyph.rgba[3], glyph.rgba[7], glyph.rgba[11]]).toEqual([
      160, 255, 122,
    ]);
    expect(glyph.fill).toBe("white");
  });

  it("leaves emoji alone, black ones too", () => {
    for (const pixel of [
      [255, 202, 40, 255],
      [96, 96, 96, 255],
      [0, 0, 0, 255],
    ] as Pixel[]) {
      const glyph = canvas(() => [pixel, [255, 255, 255, 255]]);
      expect(glyph.intrinsicColor).toBe(true);
      expect([...glyph.rgba.slice(0, 4)]).toEqual(pixel);
    }
  });
});
