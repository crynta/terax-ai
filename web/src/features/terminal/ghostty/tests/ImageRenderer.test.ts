import { describe, it, expect, vi } from "vitest";
import { TextureCache, project, rgba, withTiles } from "../ImageRenderer";

describe("terminal pictures", () => {
  const image = {
    width: 2,
    height: 1,
    pixels: new Uint8Array([255, 0, 0, 0, 255, 0]),
  };
  it("uses resolved crops and device pixels through splits and viewport shifts", () => {
    const result = new Float32Array(8);
    for (const scale of [1, 2]) {
      project(
        [1, 1, -1, 1, 5, 4, 50 * scale, 40 * scale, 1, 0, 1, 1],
        image,
        {
          viewport: {
            x: 200,
            y: 400,
            width: 100 * scale,
            height: 80 * scale,
            clipX: 5,
            clipY: 2,
          },
          cellWidth: 10 * scale,
          cellHeight: 20 * scale,
          shiftY: 2,
        },
        result,
      );
      expect(result[0]).toBeCloseTo(-1.2);
      expect(Array.from(result.slice(1))).toEqual([0.5, 1, -1, 0.5, 0, 0.5, 1]);
    }
  });
  it("shares a local fallback texture without changing the model", () => {
    const fillText = vi.fn();
    const canvas = {
      getContext: () => ({
        fillRect: vi.fn(),
        fillText,
        getImageData: () => ({ data: new Uint8ClampedArray(512 * 64 * 4) }),
      }),
    } as unknown as HTMLCanvasElement;
    const spy = vi.spyOn(document, "createElement").mockReturnValue(canvas);
    try {
      const images = {
        bitmaps: new Map([[2, image]]),
        placements: [
          [0, 1, 1, 2, 0, 0, 80, 40, 0, 0, 0, 0],
          [0, 1, 3, 7, 0, 0, 80, 40, 0, 0, 0, 0],
        ],
      };
      const first = withTiles(images);
      expect(first?.placements).toHaveLength(4);
      expect(first?.placements[1].slice(4, 8)).toEqual([0, 15, 80, 10]);
      expect(first?.bitmaps.get(0)).toBe(withTiles(images)?.bitmaps.get(0));
      expect(fillText).toHaveBeenCalledExactlyOnceWith(
        "Picture unavailable",
        256,
        32,
        488,
      );
      expect(images.bitmaps.has(0)).toBe(false);
      expect(images.placements).toHaveLength(2);
    } finally {
      spy.mockRestore();
    }
  });
  it("expands raw data without copying RGBA", () => {
    expect([...rgba(image)]).toEqual([255, 0, 0, 255, 0, 255, 0, 255]);
    expect([
      ...rgba({ ...image, pixels: new Uint8Array([20, 1, 80, 2]) }),
    ]).toEqual([20, 20, 20, 1, 80, 80, 80, 2]);
    expect([...rgba({ ...image, pixels: new Uint8Array([20, 80]) })]).toEqual([
      20, 20, 20, 255, 80, 80, 80, 255,
    ]);
    const pixels = rgba(image);
    expect(rgba({ ...image, pixels })).toBe(pixels);
  });
  it("keeps offscreen textures, releases replaced generations, and drains on dispose", () => {
    const upload = vi.fn(() => ({})),
      release = vi.fn();
    const cache = new TextureCache(upload, release);
    const bitmaps = new Map([[1, image]]);
    for (const placements of [[[1]], [], [[1]]])
      cache.sync({ placements, bitmaps });
    expect(upload).toHaveBeenCalledTimes(1);
    bitmaps.set(1, { ...image });
    cache.sync({ placements: [], bitmaps });
    expect(release).toHaveBeenCalledTimes(1);
    expect(upload).toHaveBeenCalledTimes(2);
    cache.sync();
    expect(release).toHaveBeenCalledTimes(2);
    expect(cache.entries.size).toBe(0);
  });
});
