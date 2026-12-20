import { afterEach, describe, it, expect, vi } from "vitest";
import {
  TextureCache,
  gpuImages,
  project,
  rgba,
  withTiles,
} from "../ImageRenderer";
import { COMMON } from "../gpu/shaders";
import type { WebGpuSharedResources } from "../gpu/WebGpuSharedResources";

function gpuHarness() {
  const queue = { writeBuffer: vi.fn(), writeTexture: vi.fn() };
  const device = {
    queue,
    createBuffer: () => ({ destroy: vi.fn() }),
    createTexture: () => ({ createView: vi.fn(), destroy: vi.fn() }),
    createShaderModule: vi.fn(),
    createBindGroupLayout: () => ({}),
    createPipelineLayout: vi.fn(),
    createRenderPipeline: () => ({}),
    createBindGroup: () => ({}),
    createSampler: vi.fn(),
  };
  vi.stubGlobal("GPUTextureUsage", { COPY_DST: 1, TEXTURE_BINDING: 2 });
  vi.stubGlobal("GPUBufferUsage", { VERTEX: 4, COPY_DST: 8 });
  vi.stubGlobal("GPUShaderStage", { FRAGMENT: 2 });
  const resources = {
    device,
    bindGroupLayout: {},
  } as unknown as WebGpuSharedResources;
  const renderer = gpuImages(resources, COMMON);
  return { renderer, queue, device, resources };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("terminal pictures", () => {
  const image = {
    width: 2,
    height: 1,
    pixels: new Uint8Array([255, 0, 0, 0, 255, 0]),
  };
  it("only uploads vertices when placements or projection change", () => {
    const { renderer, queue } = gpuHarness();
    const images = {
      bitmaps: new Map([[1, image]]),
      placements: [[1, 1, 1, 2, 0, 0, 80, 40, 0, 0, 2, 1]],
    };
    const viewport = {
      x: 0,
      y: 0,
      width: 100,
      height: 100,
      clipX: 0,
      clipY: 0,
    };
    const geometry = { viewport, cellWidth: 10, cellHeight: 20, shiftY: 0 };
    try {
      renderer.update(images, geometry);
      for (let x = 0; x < 10; x++) {
        const blink = {
          ...geometry,
          viewport: { ...viewport, x },
          cursor: null,
        };
        renderer.update(images, blink);
      }
      expect(queue.writeBuffer).toHaveBeenCalledOnce();
      for (const key of ["cellWidth", "cellHeight", "shiftY"] as const) {
        queue.writeBuffer.mockClear();
        renderer.update(images, { ...geometry, [key]: geometry[key] + 1 });
        renderer.update(images, geometry);
        expect(queue.writeBuffer).toHaveBeenCalledTimes(2);
      }
      for (const key of ["width", "height", "clipX", "clipY"] as const) {
        queue.writeBuffer.mockClear();
        renderer.update(images, {
          ...geometry,
          viewport: { ...viewport, [key]: viewport[key] + 1 },
        });
        renderer.update(images, geometry);
        expect(queue.writeBuffer).toHaveBeenCalledTimes(2);
      }
      queue.writeBuffer.mockClear();
      renderer.update(
        { ...images, placements: [...images.placements] },
        geometry,
      );
      expect(queue.writeBuffer).toHaveBeenCalledOnce();
      expect(queue.writeTexture).toHaveBeenCalledOnce();
    } finally {
      renderer.dispose();
    }
  });
  it("uses the terminal cursor and selection only for pictures below text", () => {
    const { renderer, device, resources } = gpuHarness();
    const pass = {
      setPipeline: vi.fn(),
      setVertexBuffer: vi.fn(),
      setBindGroup: vi.fn(),
      draw: vi.fn(),
    };
    const layers = [0, 1, 2];
    try {
      renderer.update(
        {
          bitmaps: new Map([[1, image]]),
          placements: layers.map((layer) => [
            1,
            layer,
            0,
            0,
            0,
            0,
            10,
            20,
            0,
            0,
            2,
            1,
          ]),
        },
        {
          viewport: { x: 7, y: 4, width: 100, height: 100 },
          cellWidth: 10,
          cellHeight: 20,
          shiftY: 0,
        },
      );
      for (const layer of layers)
        renderer.draw(pass as unknown as GPURenderPassEncoder, layer);
      expect(pass.draw.mock.calls).toEqual([
        [4, 1, 0, 0],
        [4, 1, 4, 1],
        [4, 1, 8, 2],
      ]);
      expect(
        device.createPipelineLayout.mock.calls[0][0].bindGroupLayouts[0],
      ).toBe(resources.bindGroupLayout);
      expect(pass.setBindGroup.mock.calls.map(([slot]) => slot)).toEqual([
        1, 1, 1,
      ]);
      const { code } = device.createShaderModule.mock.calls[0][0];
      expect(code).toContain(COMMON);
      expect(code).toMatch(
        /v\.layer != 1u[\s\S]+cursor_contains\(local,\s*cell.y\)\) \{ discard; \}/,
      );
      expect(code).toMatch(/select_color\(color.rgb,\s*cell.y,\s*lead\)/);
    } finally {
      renderer.dispose();
    }
  });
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
      cache.update({ placements, bitmaps });
    expect(upload).toHaveBeenCalledTimes(1);
    bitmaps.set(1, { ...image });
    cache.update({ placements: [], bitmaps });
    expect(release).toHaveBeenCalledTimes(1);
    expect(upload).toHaveBeenCalledTimes(2);
    cache.update();
    expect(release).toHaveBeenCalledTimes(2);
    expect(cache.entries.size).toBe(0);
  });
});
