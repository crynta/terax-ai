import type { TerminalBitmap, TerminalImages } from "./core/nativeFrame";
import type { ScreenUniformState } from "./gpu/ScreenUniform";
import type { WebGpuSharedResources } from "./gpu/WebGpuSharedResources";

type Geometry = Pick<
  ScreenUniformState,
  "viewport" | "cellWidth" | "cellHeight" | "shiftY"
>;

// Source coordinates refer to the unscaled bitmap. Destination sizes and
// offsets from Ghostty are already in device pixels, including on Retina.
export function project(
  q: number[],
  image: TerminalBitmap,
  s: Geometry,
  rect: Float32Array,
) {
  const [, , col, row, x, y, w, h, sx, sy, sw, sh] = q;
  const { width, height, clipX = 0, clipY = 0 } = s.viewport;
  rect[0] = (2 * (col * s.cellWidth + x - clipX)) / width - 1;
  rect[1] = 1 - (2 * (row * s.cellHeight + y - clipY - s.shiftY)) / height;
  rect[2] = (2 * w) / width;
  rect[3] = (-2 * h) / height;
  rect[4] = sx / image.width;
  rect[5] = sy / image.height;
  rect[6] = sw / image.width;
  rect[7] = sh / image.height;
}

export function rgba({ width, height, pixels }: TerminalBitmap) {
  const channels = pixels.length / (width * height);
  if (channels === 4) return pixels;
  const bytes = new Uint8Array(width * height * 4);
  for (let i = 0, j = 0; i < pixels.length; i += channels, j += 4) {
    bytes[j] = pixels[i];
    bytes[j + 1] = channels === 3 ? pixels[i + 1] : pixels[i];
    bytes[j + 2] = channels === 3 ? pixels[i + 2] : pixels[i];
    bytes[j + 3] = channels === 2 ? pixels[i + 1] : 255;
  }
  return bytes;
}

// Handle zero is a local fallback. One shared texture supplies both the
// flat background texel and a label that keeps its aspect ratio at any size.
let unavailable: TerminalBitmap | undefined;
export function withTiles(images?: TerminalImages): TerminalImages | undefined {
  if (!images?.placements.some((q) => q[0] === 0)) return images;
  if (!unavailable) {
    const canvas = document.createElement("canvas");
    const width = 512;
    const height = 64;
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return images;
    ctx.fillStyle = "#41444a";
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = "#d4d6db";
    ctx.font = "32px system-ui";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText("Picture unavailable", width / 2, height / 2, width - 24);
    unavailable = {
      width,
      height,
      pixels: new Uint8Array(ctx.getImageData(0, 0, width, height).data.buffer),
    };
  }
  const bitmaps = new Map(images.bitmaps);
  bitmaps.set(0, unavailable);
  const placements: number[][] = [];
  for (const q of images.placements) {
    if (q[0] !== 0) {
      placements.push(q);
      continue;
    }
    const [id, layer, x, y, dx, dy, w, h] = q;
    placements.push([id, layer, x, y, dx, dy, w, h, 0, 0, 1, 1]);
    const height = Math.min(h, w / 8, 28 * window.devicePixelRatio);
    const width = height * 8;
    placements.push([
      id,
      layer,
      x,
      y,
      dx + (w - width) / 2,
      dy + (h - height) / 2,
      width,
      height,
      0,
      0,
      512,
      64,
    ]);
  }
  return { placements, bitmaps };
}

export class TextureCache<T> {
  readonly entries = new Map<TerminalBitmap, T>();
  constructor(
    private upload: (bitmap: TerminalBitmap) => T,
    private release: (texture: T) => void,
  ) {}
  sync(images?: TerminalImages) {
    const live = new Set(images?.bitmaps.values());
    for (const [image, texture] of this.entries)
      if (!live.has(image)) {
        this.release(texture);
        this.entries.delete(image);
      }
    for (const image of live)
      if (!this.entries.has(image)) this.entries.set(image, this.upload(image));
  }
}

const WGSL = `
struct Vertex { @builtin(position) pos: vec4f, @location(0) uv: vec2f, @location(1) @interpolate(flat) crop: vec4f };
@vertex fn vertex(@builtin(vertex_index) n:u32,@location(0) dst:vec4f,@location(1) src:vec4f)-> Vertex {
 let corner=vec2f(f32(n&1u),f32(n>>1u));
 return Vertex(vec4f(dst.xy+corner*dst.zw,0,1),src.xy+corner*src.zw,src);
}
@group(0) @binding(0) var picture:texture_2d<f32>;
@group(0) @binding(1) var filtering:sampler;
@fragment fn fragment(v:Vertex)->@location(0) vec4f {
 let inset=vec2f(0.5)/vec2f(textureDimensions(picture));
 return textureSample(picture,filtering,clamp(v.uv,v.crop.xy+inset,v.crop.xy+v.crop.zw-inset));
}`;

export function gpuImages({ device, format }: WebGpuSharedResources) {
  const module = device.createShaderModule({ code: WGSL });
  const pipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: {
      module,
      entryPoint: "vertex",
      buffers: [
        {
          arrayStride: 32,
          stepMode: "instance",
          attributes: [
            { shaderLocation: 0, format: "float32x4", offset: 0 },
            { shaderLocation: 1, format: "float32x4", offset: 16 },
          ],
        },
      ],
    },
    fragment: {
      module,
      entryPoint: "fragment",
      targets: [
        {
          format,
          blend: {
            color: { srcFactor: "src-alpha", dstFactor: "one-minus-src-alpha" },
            alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha" },
          },
        },
      ],
    },
    primitive: { topology: "triangle-strip" },
  });
  const sampler = device.createSampler({
    minFilter: "linear",
    magFilter: "linear",
  });
  const cache = new TextureCache(
    ({ width, height, pixels }) => {
      const size = { width, height };
      const texture = device.createTexture({
        size,
        format: "rgba8unorm",
        usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING,
      });
      device.queue.writeTexture(
        { texture },
        rgba({ width, height, pixels }),
        { bytesPerRow: width * 4 },
        size,
      );
      const group = device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: texture.createView() },
          { binding: 1, resource: sampler },
        ],
      });
      return { texture, group };
    },
    ({ texture }) => texture.destroy(),
  );
  let buffer: GPUBuffer | undefined;
  let data = new Float32Array(0);
  let current: TerminalImages | undefined;
  let source: TerminalImages | undefined;
  let screen: Geometry | undefined;
  return {
    update(images: TerminalImages | undefined, s: Geometry) {
      if (source !== images) {
        source = images;
        current = withTiles(images);
        cache.sync(current);
      } else if (screen === s) return;
      images = current;
      screen = s;
      if (!images?.placements.length) return;
      const size = images.placements.length * 8;
      if (size > data.length) {
        data = new Float32Array(size);
        buffer?.destroy();
        buffer = device.createBuffer({
          size: size * 4,
          usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
        });
      }
      images.placements.forEach((q, i) => {
        const image = images.bitmaps.get(q[0]);
        if (image) project(q, image, s, data.subarray(i * 8));
      });
      if (buffer) device.queue.writeBuffer(buffer, 0, data, 0, size);
    },
    draw(pass: GPURenderPassEncoder, layer: number) {
      if (!buffer || !current) return;
      let bound = false;
      for (const [i, q] of current.placements.entries()) {
        if (q[1] !== layer) continue;
        const image = current.bitmaps.get(q[0]);
        const texture = image && cache.entries.get(image);
        if (!texture) continue;
        if (!bound) {
          pass.setPipeline(pipeline);
          pass.setVertexBuffer(0, buffer);
          bound = true;
        }
        pass.setBindGroup(0, texture.group);
        pass.draw(4, 1, 0, i);
      }
    },
    dispose() {
      cache.sync();
      buffer?.destroy();
    },
  };
}

export function glImages(
  gl: WebGL2RenderingContext,
  compile: (gl: WebGL2RenderingContext, v: string, f: string) => WebGLProgram,
) {
  const program = compile(
    gl,
    `#version 300 es
uniform vec4 dst,src;
out vec2 uv;
void main(){
 vec2 corner=vec2(gl_VertexID&1,gl_VertexID>>1);
 gl_Position=vec4(dst.xy+corner*dst.zw,0.,1.);
 uv=src.xy+corner*src.zw;
}`,
    `#version 300 es
precision highp float;
uniform sampler2D picture;
in vec2 uv;
uniform vec4 src;
out vec4 color;
void main(){
 vec2 inset=0.5/vec2(textureSize(picture,0));
 color=texture(picture,clamp(uv,src.xy+inset,src.xy+src.zw-inset));
}`,
  );
  const dst = gl.getUniformLocation(program, "dst"),
    src = gl.getUniformLocation(program, "src");
  const data = new Float32Array(8);
  const cache = new TextureCache(
    (image) => {
      const texture = gl.createTexture();
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texImage2D(
        gl.TEXTURE_2D,
        0,
        gl.RGBA,
        image.width,
        image.height,
        0,
        gl.RGBA,
        gl.UNSIGNED_BYTE,
        rgba(image),
      );
      return texture;
    },
    (texture) => gl.deleteTexture(texture),
  );
  let current: TerminalImages | undefined;
  let source: TerminalImages | undefined;
  return {
    update(images?: TerminalImages) {
      if (images === source) return false;
      source = images;
      current = withTiles(images);
      cache.sync(current);
      return true;
    },
    draw(
      layer: number,
      width: number,
      height: number,
      cols: number,
      rows: number,
    ) {
      if (!current) return;
      const geometry = {
        viewport: { width, height, x: 0, y: 0 },
        cellWidth: width / cols,
        cellHeight: height / rows,
        shiftY: 0,
      };
      for (const q of current.placements) {
        if (q[1] !== layer) continue;
        const image = current.bitmaps.get(q[0]);
        const texture = image && cache.entries.get(image);
        if (!image || !texture) continue;
        project(q, image, geometry, data);
        gl.enable(gl.BLEND);
        gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
        gl.useProgram(program);
        gl.bindVertexArray(null);
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.uniform4fv(dst, data, 0, 4);
        gl.uniform4fv(src, data, 4, 4);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      }
    },
    dispose() {
      cache.sync();
      gl.deleteProgram(program);
    },
  };
}
