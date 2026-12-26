/*
 * Standalone renderer harness: draws a fixed test pattern through the real
 * WebGPU surface and the real Ghostty model, and can read the presented canvas
 * back as exact RGBA. The same page runs against any source tree
 * (TERAX_VISUAL_SOURCE_ROOT), which is how two renderer versions are compared.
 * See README.md for the query parameters and workflow.
 */
import "@/app/styles/fonts.css";
import { terminalResizeInteractionActive } from "@/core/terminalResizeInteraction";
import { guardCaptureGeometry } from "./captureGeometry";

const params = new URLSearchParams(location.search);
let fakeRatio = Number(params.get("dpr"));
if (fakeRatio > 0) {
  Object.defineProperty(window, "devicePixelRatio", {
    get: () => fakeRatio,
    configurable: true,
  });
  // The engine's device-pixel boxes belong to the real ratio, not the faked one: observe the
  // content box only, so every size derives from the faked ratio.
  const observe = ResizeObserver.prototype.observe;
  ResizeObserver.prototype.observe = function (target, options) {
    return observe.call(this, target, options?.box === "device-pixel-content-box" ? undefined : options);
  };
}
// Lets a test change the ratio live, as dragging between displays would.
(window as unknown as { __setDpr: (value: number) => void }).__setDpr = (value) => {
  fakeRatio = value;
  window.dispatchEvent(new Event("resize"));
};

// A pane that is not on screen never fires requestAnimationFrame, which stalls
// the renderer. Timers keep it running so captures work headlessly.
if (params.get("raf") !== "native") {
  window.requestAnimationFrame = (callback) =>
    window.setTimeout(() => callback(performance.now()), 16);
  window.cancelAnimationFrame = (handle) => window.clearTimeout(handle);
}

type ReadbackState = {
  device: GPUDevice | null;
  texture: GPUTexture | null;
  pending: Array<(texture: GPUTexture) => void>;
};
const readback: ReadbackState = { device: null, texture: null, pending: [] };

function installReadbackHooks(): void {
  const requestDevice = GPUAdapter.prototype.requestDevice;
  const textureLimit = Number(params.get("maxtex"));
  GPUAdapter.prototype.requestDevice = async function (descriptor) {
    const device = await requestDevice.call(this, descriptor);
    readback.device = device;
    if (textureLimit > 0) {
      // Lets the atlas hit its capacity at a small size, to exercise eviction.
      Object.defineProperty(device, "limits", {
        value: { maxTextureDimension2D: textureLimit },
      });
    }
    return device;
  };
  const proto = GPUCanvasContext.prototype;
  const configure = proto.configure;
  proto.configure = function (config) {
    return configure.call(this, {
      ...config,
      usage: (config.usage ?? GPUTextureUsage.RENDER_ATTACHMENT) | GPUTextureUsage.COPY_SRC,
    });
  };
  const getCurrentTexture = proto.getCurrentTexture;
  proto.getCurrentTexture = function () {
    const texture = getCurrentTexture.call(this);
    readback.texture = texture;
    return texture;
  };
  const submit = GPUQueue.prototype.submit;
  GPUQueue.prototype.submit = function (buffers) {
    submit.call(this, buffers);
    const waiting = readback.pending.splice(0);
    if (waiting.length > 0 && readback.texture) {
      for (const resolve of waiting) resolve(readback.texture);
    }
  };
}
if ("gpu" in navigator) installReadbackHooks();

// The WebGL renderer clears its drawing buffer after presenting; keeping it lets
// the harness read the last frame back with readPixels.
let webglContext: WebGL2RenderingContext | null = null;
{
  const getContext: (kind: string, options?: unknown) => RenderingContext | null =
    HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (
    this: HTMLCanvasElement,
    kind: string,
    options?: unknown,
  ) {
    const context = getContext.call(
      this,
      kind,
      kind === "webgl2"
        ? { ...(options as object), preserveDrawingBuffer: true }
        : options,
    );
    if (kind === "webgl2") webglContext = context as WebGL2RenderingContext | null;
    return context;
  } as typeof HTMLCanvasElement.prototype.getContext;
}

const [
  { getGhosttyCoreRuntime },
  { WebGpuTerminalSurface },
  terminalVisuals,
  terminalFit,
  fonts,
] = await Promise.all([
  import("@/features/terminal/ghostty/GhosttyCoreRuntime"),
  import("@/features/terminal/ghostty/gpu/WebGpuTerminalSurface"),
  import("@/features/terminal/ghostty/gpu/terminalVisuals"),
  import("@/features/terminal/ghostty/gpu/TerminalFit"),
  import("@/core/fonts"),
]);

// Progress marker for debugging a page that never becomes ready.
const stage = (name: string) => {
  (window as unknown as { __stage: string }).__stage = name;
};
const host = document.querySelector("#host") as HTMLElement;
const info = document.querySelector("#info") as HTMLElement;
const number = (key: string, fallback: number) => {
  const value = Number(params.get(key));
  return params.has(key) && Number.isFinite(value) ? value : fallback;
};
const stageElement = document.querySelector("#stage") as HTMLElement;
stageElement.style.setProperty("--area-width", `${number("aw", 1600)}px`);
stageElement.style.setProperty("--area-height", `${number("ah", 1000)}px`);
host.style.setProperty("--host-width", `${number("w", 1000)}px`);
host.style.setProperty("--host-height", `${number("h", 640)}px`);
host.style.setProperty("--host-left", `${number("left", 0)}px`);
host.style.setProperty("--host-top", `${number("top", 0)}px`);

const PALETTE = [
  [0x1b, 0x1d, 0x1f], [0xe0, 0x55, 0x55], [0x6f, 0xc3, 0x6f], [0xe5, 0xc0, 0x7b],
  [0x61, 0xaf, 0xef], [0xc6, 0x78, 0xdd], [0x56, 0xb6, 0xc2], [0xd0, 0xd4, 0xd9],
  [0x5c, 0x63, 0x70], [0xff, 0x6b, 0x6b], [0x8e, 0xe0, 0x8e], [0xff, 0xdf, 0x8e],
  [0x82, 0xc4, 0xff], [0xe0, 0x9b, 0xf5], [0x7e, 0xdc, 0xe6], [0xff, 0xff, 0xff],
] as const;
const theme = {
  background: [0x16, 0x18, 0x1b],
  foreground: [0xd0, 0xd4, 0xd9],
  cursor: [0xf0, 0xc0, 0x40],
  cursorText: [0x10, 0x40, 0xd0],
  selection: { color: [0x50, 0x80, 0xc0], alpha: 0.45 },
  palette: PALETTE,
} as const;
const pack = (color: readonly number[]) => (color[0] << 16) | (color[1] << 8) | color[2];

const font = {
  family: params.get("ff") ?? fonts.resolveFontFamily(""),
  size: number("fs", 14),
  lineHeight: number("lh", 1.2),
  letterSpacing: number("ls", 0),
  weight: "400",
};

stage("fonts");
await fonts.ensureMonoFontsLoaded();
await document.fonts.ready;
stage("measure");
const initialMetrics = await terminalVisuals.measureTerminalFont(font);
stage("model");
const core = getGhosttyCoreRuntime();
const model = await core.createModel({
  leafId: 1,
  backend: "ghostty-webgpu",
  cols: 100,
  rows: 30,
  config: {
    scrollbackLimit: 2000,
    fgColor: pack(theme.foreground),
    bgColor: pack(theme.background),
    cursorColor: pack(theme.cursor),
    palette: PALETTE.map(pack),
    cursorStyle: (params.get("cursor") as "block" | "bar" | "underline") ?? "block",
    cursorBlink: params.get("blink") === "1",
  },
});
stage("surface");
const surfaceOptions = {
  model,
  metrics: initialMetrics,
  theme: theme as never,
  cursorBlink: params.get("blink") === "1",
  cursorStyle: (params.get("cursor") as "block" | "bar" | "underline") ?? "block",
  onResize: () => {},
  onError: (error: Error) => {
    info.textContent = `error: ${error.message}`;
    console.error(error);
  },
};
async function createSurface(kind: string) {
  if (kind === "webgl") {
    const { WebGlTerminalSurface } = await import(
      "@/features/terminal/ghostty/webgl/WebGlTerminalSurface"
    );
    return new WebGlTerminalSurface(surfaceOptions) as unknown as Awaited<
      ReturnType<typeof WebGpuTerminalSurface.create>
    >;
  }
  return WebGpuTerminalSurface.create(surfaceOptions);
}
let surfaceKind = params.get("renderer") ?? "webgpu";
let surface = await createSurface(surfaceKind);
stage("attach");
surface.attach(host);
surface.setVisible(true);
surface.setFocused(true);
// The session rebuilds a surface's glyphs when a lazily loaded symbol face arrives
// (`TerminalFontSpec.symbols`); so does the harness.
fonts.subscribeSymbolFonts(async () => {
  const next = await terminalVisuals.measureTerminalFont({ ...font, symbols: fonts.symbolFontEpoch() });
  surfaceOptions.metrics = next;
  surface.setFontMetrics(next);
});

const encoder = new TextEncoder();
const write = (text: string) => model.write(encoder.encode(text));
const frames = (count = 2) =>
  new Promise<void>((resolve) => {
    const step = (left: number) =>
      left <= 0 ? resolve() : requestAnimationFrame(() => step(left - 1));
    step(count);
  });
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

function pattern(): string {
  const esc = "\x1b[";
  const lines: string[] = [];
  const colored = (code: string, text: string) => `${esc}${code}m${text}${esc}0m`;
  lines.push(
    `${colored("1;38;5;81", "Terax renderer harness")}  dpr=${window.devicePixelRatio} font=${font.size}px`,
  );
  lines.push(" !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~");
  lines.push(`regular: The quick brown fox jumps over the lazy dog 0123456789 {}[]()<>`);
  lines.push(`${colored("1", "bold:    The quick brown fox jumps over the lazy dog 0123456789 {}[]()<>")}`);
  lines.push(`${colored("3", "italic:  The quick brown fox jumps over the lazy dog 0123456789 {}[]()<>")}`);
  lines.push(`${colored("1;3", "bold-it: The quick brown fox jumps over the lazy dog 0123456789 {}[]()<>")}`);
  lines.push("┌──┬──┐ ╔══╦══╗ ╭──╮  ├──┼──┤ ║  ║  ║ │  │  │  └──┴──┘ ╚══╩══╝ ╰──╯  ▀▄█▌▐ ░▒▓ ▁▂▃▄▅▆▇█");
  lines.push("│ box ││ box │  ┃ heavy ┃  ┏━━┓  ┗━━┛   ◢◣◤◥  ⣿⣷⣯  ← ↑ → ↓  ✓ ✗ ★ ☆");
  lines.push(
    [
      colored("4", "single"),
      colored("4:2", "double"),
      colored("4:3", "curly"),
      colored("4:4", "dotted"),
      colored("4:5", "dashed"),
      colored("4;58;2;255;90;90", "red-line"),
      colored("4:3;58;2;90;220;120", "green-curly"),
      colored("9", "strike"),
      colored("53", "overline"),
      colored("4;9;53", "all-three"),
    ].join("  "),
  );
  lines.push(
    [
      colored("2", "faint text"),
      colored("5", "blinking"),
      colored("7", "inverse"),
      colored("8", "invisible") + "(<-hidden)",
      colored("1;7", "bold-inv"),
      colored("31;47", "red-on-white"),
      colored("97;44", "white-on-blue"),
      colored("2;4", "faint-underline"),
    ].join("  "),
  );
  let fg = "";
  let bg = "";
  for (let i = 0; i < 8; i += 1) {
    fg += colored(`3${i}`, "ab ") + colored(`9${i}`, "ab ");
    bg += colored(`4${i}`, "  ") + colored(`10${i}`, "  ");
  }
  lines.push(`${fg}${bg}`);
  let strip = "";
  for (let i = 16; i < 52; i += 1) strip += colored(`48;5;${i}`, " ");
  for (let i = 196; i < 232; i += 1) strip += colored(`48;5;${i}`, " ");
  lines.push(strip);
  let ramp = "";
  for (let i = 0; i < 60; i += 1) {
    const v = Math.round((i / 59) * 255);
    ramp += colored(`48;2;${v};${255 - v};${Math.round(v / 2)};38;2;${255 - v};${v};255`, "x");
  }
  lines.push(ramp);
  lines.push("日本語のテキスト 你好，世界 한국어 テスト|ab|日本|cd| wide→" + colored("4:3;58;2;255;200;0", "日本語") + " " + colored("44", "日本") + colored("9", "語") + " " + colored("7", "反転"));
  lines.push("ｆｕｌｌｗｉｄｔｈ ＡＢＣ １２３  ｗ｜ａ｜ｄ  ｜日｜本｜ ｜i｜i｜");
  lines.push("emoji: 😀 🚀 ❤️ 👍🏽 👨‍👩‍👧 🇯🇵 🏳️‍🌈 ✅ ⭐  mixed: a😀b🚀c  " + colored("4", "😀😀") + colored("41", "🚀"));
  lines.push("combining: é ñ ü x̣̃ é̂ Å ǻ  ligature-ish: -> => != <= >= :: === !== ///");
  lines.push("overhang: j g y q p f ℓ ∫ ƒ  ij  AVAWAVA  " + colored("41", "fj") + colored("42", "jf") + colored("44", "ff") + " " + colored("1;3;41", "fff"));
  lines.push("needle in a haystack with needle and another NEEDLE, needle;needle");
  lines.push("selected line one: lorem ipsum dolor sit amet");
  lines.push("selected line two: consectetur adipiscing elit 日本語 end");
  lines.push("selected line three: sed do eiusmod tempor");
  lines.push("rect block A: 0123456789 0123456789 0123456789");
  lines.push("rect block B: abcdefghij abcdefghij abcdefghij");
  lines.push("cursor line> ");
  return lines.join("\r\n");
}

write("\x1b[2J\x1b[H");
if (params.get("stress")) {
  // Thousands of distinct glyphs, then the deterministic pattern again.
  // stress=2 waits for every page to be drawn (fills the atlas); stress=1
  // outpaces the renderer (exercises backlog shedding).
  let seed = 0;
  for (let page = 0; page < 10; page += 1) {
    let text = "\x1b[H";
    for (let index = 0; index < 1900; index += 1) {
      text += String.fromCodePoint(0x4e00 + seed++);
    }
    write(text);
    if (params.get("stress") === "2") await settle();
    else await sleep(120);
  }
  write("\x1b[2J\x1b[H");
}
const patternName = params.get("pattern") ?? "full";
const glyphPatterns = ["colors", "icons", "cursor"];
const glyphPattern = glyphPatterns.includes(patternName) ? await import("./glyphPattern") : null;
let glyphCases: unknown = null;
if (patternName === "sprites") {
  const sprites = await import("./spritePattern");
  write(sprites.spriteAnsi());
} else if (glyphPattern) {
  if (patternName === "colors") {
    const built = glyphPattern.colorsPattern(PALETTE as never);
    glyphCases = built.cases;
    write(`\x1b[?25l${built.ansi}`);
  } else if (patternName === "icons") {
    // The last-column rows need the grid the fit settles on, not the model's initial one.
    await frames(6);
    const built = glyphPattern.iconsPattern((surface.diagnostics() as unknown as { cols: number }).cols);
    glyphCases = built;
    // Mode 2027 clusters ZWJ sequences, flags and skin tones into one two-cell grapheme.
    write(`\x1b[?25l\x1b[?2027h${built.ansi}`);
  } else {
    write(glyphPattern.cursorPattern());
    const target =
      glyphPattern.CURSOR_TARGETS[(params.get("cursorAt") ?? "letter") as "letter" | "wide" | "colored" | "flame"];
    glyphCases = target;
    write(`\x1b[${target.row + 1};${target.col + 1}H`);
  }
} else if (patternName !== "empty") write(pattern());
const selectSpec = params.get("select");
const searchTerm = params.get("search");

stage("settle");
// A glob, because a revision without lazily loaded glyph code must still load.
const lazyGlyphs = Object.values(
  import.meta.glob("@/features/terminal/ghostty/gpu/builtin/lazyGlyphs.ts"),
)[0] as undefined | (() => Promise<{ loadLazyBuiltin(): Promise<void> }>);

async function settle(): Promise<void> {
  if (patternName === "sprites" && lazyGlyphs) {
    // Sextants, octants and legacy computing shapes draw from code that loads on first
    // use; its arrival rebuilds the atlas like the icon face's.
    await (await lazyGlyphs()).loadLazyBuiltin();
    await sleep(300);
  }
  if (patternName === "icons") {
    // The Material Design icon face loads on first use; its arrival rebuilds the atlas.
    for (let attempt = 0; attempt < 100 && fonts.extendedSymbolsPending(); attempt += 1) await sleep(50);
    await sleep(300);
  }
  for (let attempt = 0; attempt < 200; attempt += 1) {
    await frames(2);
    const stats = surface.diagnostics();
    if (!terminalResizeInteractionActive() && !stats.pendingGlyphs && !stats.fit?.pending) break;
    if (attempt === 199) throw new Error("Terminal grid did not settle before capture");
  }
  // The pane keeps its background over the canvas until the first GPU frame
  // completes. Animation callbacks alone can run ahead of a software adapter.
  if (surfaceKind === "webgpu" && readback.device) {
    let timer: number | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = window.setTimeout(() => reject(new Error("WebGPU did not finish drawing within 10 seconds")), 10_000);
    });
    try {
      await Promise.race([readback.device.queue.onSubmittedWorkDone(), timeout]);
    } finally {
      window.clearTimeout(timer);
    }
  }
  await frames(2);
}

function applySelection(spec: string): void {
  const [startRow, startCol, endRow, endCol, rect] = spec.split(",").map(Number);
  model.setSelection?.({
    anchor: { line: model.bufferLineAtViewportRow(startRow), column: startCol },
    focus: { line: model.bufferLineAtViewportRow(endRow), column: endCol },
    rectangular: rect === 1,
  });
}

if (selectSpec) applySelection(selectSpec);
if (searchTerm) {
  surface.searchController().findNext(searchTerm);
  // The search engine loads on the first find (a revision before that is synchronous).
  await sleep(300);
}
await settle();

type Capture = { width: number; height: number; rgba: Uint8Array<ArrayBuffer> };

function captureMetrics() {
  const metrics = terminalVisuals.metricsForScale(surfaceOptions.metrics, terminalVisuals.devicePixelScale());
  const cell = surface.cellSize();
  if (cell.width !== metrics.cellWidth || cell.height !== metrics.cellHeight) {
    throw new Error("Wait for the terminal to adopt the new display scale");
  }
  return metrics;
}

// Reads the pane's part of the window canvas in the most recent frame.
async function captureFrame(metrics = captureMetrics()): Promise<Capture> {
  const grid = surface.diagnostics();
  const { cols, rows, viewport } = grid;
  const width = cols * metrics.deviceCellWidth;
  const height = rows * metrics.deviceCellHeight;
  if (!width || !height) throw new Error("No terminal grid to capture");
  if (surfaceKind === "webgl") return captureWebGl(width, height);
  const checkGeometry = guardCaptureGeometry(grid, metrics, window.devicePixelRatio);
  const wait = new Promise<GPUTexture>((resolve) => {
    readback.pending.push(resolve);
  });
  surface.setTheme(theme as never);
  const texture = await wait;
  checkGeometry(surface.diagnostics(), captureMetrics(), window.devicePixelRatio);
  const x0 = viewport?.x ?? 0;
  const y0 = viewport?.y ?? 0;
  if (x0 < 0 || y0 < 0 || x0 + width > texture.width || y0 + height > texture.height) {
    throw new Error("The WebGPU texture does not contain the whole terminal grid");
  }
  const device = readback.device as GPUDevice;
  const bytesPerRow = Math.ceil((texture.width * 4) / 256) * 256;
  const buffer = device.createBuffer({
    size: bytesPerRow * texture.height,
    usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
  });
  const commands = device.createCommandEncoder();
  commands.copyTextureToBuffer({ texture }, { buffer, bytesPerRow }, [texture.width, texture.height]);
  device.queue.submit([commands.finish()]);
  await buffer.mapAsync(GPUMapMode.READ);
  const source = new Uint8Array(buffer.getMappedRange());
  const rgba = new Uint8Array(width * height * 4);
  const bgra = texture.format.startsWith("bgra");
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const from = (y0 + y) * bytesPerRow + (x0 + x) * 4;
      const to = (y * width + x) * 4;
      rgba[to] = source[from + (bgra ? 2 : 0)];
      rgba[to + 1] = source[from + 1];
      rgba[to + 2] = source[from + (bgra ? 0 : 2)];
      rgba[to + 3] = 255;
    }
  }
  buffer.unmap();
  buffer.destroy();
  checkGeometry(surface.diagnostics(), captureMetrics(), window.devicePixelRatio);
  return { width, height, rgba };
}

// Reads the WebGL renderer's last frame (top row first).
function captureWebGl(width: number, height: number): Capture {
  const gl = webglContext;
  if (!gl) throw new Error("no WebGL context to read back");
  if (width > gl.drawingBufferWidth || height > gl.drawingBufferHeight) {
    throw new Error("The WebGL buffer does not contain the whole terminal grid");
  }
  const flipped = new Uint8Array(width * height * 4);
  gl.readPixels(0, gl.drawingBufferHeight - height, width, height, gl.RGBA, gl.UNSIGNED_BYTE, flipped);
  const rgba = new Uint8Array(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    rgba.set(
      flipped.subarray((height - 1 - y) * width * 4, (height - y) * width * 4),
      y * width * 4,
    );
  }
  for (let alpha = 3; alpha < rgba.length; alpha += 4) rgba[alpha] = 255;
  return { width, height, rgba };
}

async function post(name: string, body: BodyInit): Promise<void> {
  const response = await fetch(`/__save/${name}`, { method: "POST", body });
  if (!response.ok) throw new Error(`save ${name} failed`);
}

async function swapTo(kind: string): Promise<{ before: string; after: string }> {
  const before = model.renderFormat();
  const previous = surface;
  surface = await createSurface(kind);
  surfaceKind = kind;
  surface.attach(host);
  surface.setVisible(true);
  surface.setFocused(true);
  previous.dispose();
  await settle();
  return { before, after: model.renderFormat() };
}

const api = {
  gutter: terminalFit.TERMINAL_RIGHT_GUTTER_CSS_PX ?? 0,
  get surface() {
    return surface;
  },
  swapTo,
  model,
  write,
  frames,
  sleep,
  settle,
  applySelection,
  async capture(name: string) {
    await settle();
    const captured = surface;
    const result = await captureFrame();
    if (surface !== captured) throw new Error("Renderer changed during capture");
    const meta = {
      name,
      renderer: captured instanceof WebGpuTerminalSurface ? "webgpu" : "webgl",
      pattern: patternName,
      width: result.width,
      height: result.height,
      dpr: window.devicePixelRatio,
      stats: surface.diagnostics(),
    };
    await post(`${name}.rgba`, result.rgba);
    await post(`${name}.json`, JSON.stringify(meta));
    return meta;
  },
  diagnostics: () => surface.diagnostics(),
  /**
   * Checks the capture of `pattern=colors|icons|cursor` (ANSI 16/256/truecolor foregrounds, private-use
   * icons, CJK and emoji staying in their cells, a block cursor over a glyph) and saves
   * `<name>.check.json`; `compare.mjs check` prints it.
   */
  async glyphCheck(name: string) {
    await settle();
    const metrics = captureMetrics();
    const [check, frame] = await Promise.all([import("./glyphCheck"), captureFrame(metrics)]);
    const geometry = {
      cellWidth: metrics.deviceCellWidth,
      cellHeight: metrics.deviceCellHeight,
    };
    let report: Record<string, unknown>;
    if (patternName === "colors") {
      report = check.checkColors(frame, glyphCases as never, geometry, theme.background, theme.foreground);
    } else if (patternName === "icons") {
      const icons = glyphCases as { cases: never; equal: never };
      const first = check.checkIcons(frame, icons.cases, geometry, theme.background);
      const second = check.checkEqualCells(frame, icons.equal, geometry);
      report = {
        ok: first.ok && second.ok,
        checked: first.checked + second.checked,
        failures: [...first.failures, ...second.failures],
      };
    } else {
      const style = (params.get("cursor") as "block" | "bar" | "underline") ?? "block";
      const at = params.get("cursorAt") ?? "letter";
      report = check.checkCursor(
        frame,
        geometry,
        glyphCases as never,
        at === "wide" ? 2 : 1,
        style,
        {
          cursor: theme.cursor,
          cursorText: theme.cursorText,
          foreground: theme.foreground,
          background: theme.background,
        },
        at === "flame" && style === "block",
      );
    }
    const meta = {
      name,
      pattern: patternName,
      dpr: window.devicePixelRatio,
      renderer: surfaceKind,
      cell: `${geometry.cellWidth}x${geometry.cellHeight}`,
      ...report,
    };
    await post(`${name}.check.json`, JSON.stringify(meta));
    return meta;
  },
  /**
   * Resizes the terminal area and the pane host together, like dragging the window edge, and
   * fires the window `resize` event (a hidden browser pane delivers no ResizeObserver callbacks).
   */
  async resizeTo(width: number, height: number) {
    stageElement.style.setProperty("--area-width", `${width + number("left", 0)}px`);
    stageElement.style.setProperty("--area-height", `${height + number("top", 0)}px`);
    host.style.setProperty("--host-width", `${width}px`);
    host.style.setProperty("--host-height", `${height}px`);
    window.dispatchEvent(new Event("resize"));
    await frames(3);
  },
  /** What the native live-resize notification does on macOS. */
  async gesture(active: boolean) {
    const module = await import("@/core/terminalResizeGesture");
    module.setNativeLiveResize(active);
    await frames(2);
  },
  /**
   * `pattern=sprites` only: measures line continuity across cell boundaries and,
   * when the revision has the procedural glyph generator, compares the frame
   * with the one it predicts. Saves `<name>.check.json`.
   */
  async spriteCheck(name: string) {
    await settle();
    const metrics = captureMetrics();
    const [sprites, check, frame] = await Promise.all([
      import("./spritePattern"),
      import("./spriteCheck"),
      captureFrame(metrics),
    ]);
    const geometry = {
      cellWidth: metrics.deviceCellWidth,
      cellHeight: metrics.deviceCellHeight,
    };
    const rows = sprites.spriteRows();
    const report: Record<string, unknown> = {
      name,
      dpr: window.devicePixelRatio,
      renderer: surfaceKind,
      cell: `${geometry.cellWidth}x${geometry.cellHeight}`,
      seams: check.checkSeams(frame, rows, geometry),
    };
    // A glob, because a revision without the generator must still load.
    const loadBuiltin = Object.values(
      import.meta.glob("@/features/terminal/ghostty/gpu/BuiltinGlyphs.ts"),
    )[0] as undefined | (() => Promise<Record<string, any>>);
    if (loadBuiltin) {
      const builtin = await loadBuiltin();
      const renderer = new builtin.BuiltinGlyphRenderer(
        builtin.builtinGlyphSpec(metrics),
      );
      report.thickness = renderer.spec.thickness;
      report.expected = check.checkExpected(frame, rows, geometry, (codepoint) =>
        renderer.render(codepoint),
      );
    } else {
      report.expected = null; // this revision draws these glyphs from the font
    }
    await post(`${name}.check.json`, JSON.stringify(report, null, 2));
    return report;
  },
  async runtime() {
    const module = await import("@/features/terminal/ghostty/gpu/WebGpuTerminalRuntime");
    return module.webGpuTerminalRuntimeDiagnostics();
  },
};
(window as unknown as { harness: typeof api }).harness = api;
const stats = surface.diagnostics() as unknown as Record<string, number>;
info.textContent = `dpr ${window.devicePixelRatio}  ${stats.cols}x${stats.rows}  cell ${stats.deviceCellWidth ?? "?"}x${stats.deviceCellHeight ?? "?"} dev px`;
document.title = "harness ready";
const autoCapture = params.get("capture");
if (autoCapture) {
  await api.capture(autoCapture);
  if (patternName === "sprites") {
    (window as unknown as { __spriteCheck: unknown }).__spriteCheck =
      await api.spriteCheck(autoCapture);
  }
  if (glyphPattern) {
    (window as unknown as { __glyphCheck: unknown }).__glyphCheck =
      await api.glyphCheck(autoCapture);
  }
  document.title = `captured ${autoCapture}`;
}

// ?bench=spinner|rewrite|stream&ticks=N measures main-thread time per frame
// by driving prepareFrame and encode directly (no scheduler), after a warm-up.
const benchKind = params.get("bench");
if (benchKind) {
  const runtimeModule = await import("@/features/terminal/ghostty/gpu/WebGpuTerminalRuntime");
  const runtime = await runtimeModule.getWebGpuTerminalRuntime();
  const resources = runtime.resources();
  // The scheduler must not render concurrently with the measured calls.
  window.requestAnimationFrame = () => 0;
  const ticks = number("ticks", 300);
  const warmup = 40;
  const rows = (surface.diagnostics() as unknown as { rows: number }).rows;
  const colorize = (text: string, color: number) => `\x1b[38;5;${color}m${text}\x1b[0m`;
  const dynamic = (tick: number): string => {
    const spinner = "|/-\\"[tick % 4];
    let out = "";
    for (let row = 4; row < rows; row += 1) {
      const body =
        row === 4
          ? `${spinner} Working (${tick}s)  esc to interrupt`
          : `${colorize("•", 70 + (row % 6))} step ${row} of ${rows}: reading files, analyzing λ 日本語 and writing output ${"=".repeat(20 + (row % 7))}`;
      out += `\x1b[${row + 1};1H\x1b[2K${body}`;
    }
    return out;
  };
  const content = (tick: number): string => {
    if (benchKind === "stream") {
      return `${colorize(`token ${tick}`, 33 + (tick % 8))} lorem ipsum dolor sit amet consectetur adipiscing elit ${tick} ${"x".repeat(tick % 40)}\r\n`;
    }
    if (benchKind === "rewrite") return dynamic(0);
    return dynamic(tick);
  };
  // The window canvas is not involved: panes draw into an offscreen target of their own size.
  const rect = (surface.diagnostics() as unknown as {
    viewport: { x: number; y: number; width: number; height: number };
  }).viewport;
  const target = resources.device.createTexture({
    size: [rect.x + rect.width, rect.y + rect.height],
    format: resources.format,
    usage: GPUTextureUsage.RENDER_ATTACHMENT,
  });
  const targetView = target.createView();
  const drawPane = (): GPUCommandBuffer => {
    const commands = resources.device.createCommandEncoder();
    const pass = commands.beginRenderPass({
      colorAttachments: [
        { view: targetView, loadOp: "clear", storeOp: "store", clearValue: { r: 0, g: 0, b: 0, a: 1 } },
      ],
    });
    pass.setViewport(rect.x, rect.y, rect.width, rect.height, 0, 1);
    pass.setScissorRect(rect.x, rect.y, rect.width, rect.height);
    surface.encode(pass, resources);
    pass.end();
    return commands.finish();
  };
  // performance.now() is coarsened to 0.1 ms, so time batches of ticks.
  const BATCH = 10;
  const tickTimes: number[] = [];
  let drawn = 0;
  for (let batch = 0; batch < (ticks + warmup) / BATCH; batch += 1) {
    const measured = batch * BATCH >= warmup;
    const t0 = performance.now();
    for (let index = 0; index < BATCH; index += 1) {
      const tick = batch * BATCH + index;
      write(content(tick));
      if (surface.prepareFrame(resources)) {
        resources.device.queue.submit([drawPane()]);
        if (measured) drawn += 1;
      }
    }
    const elapsed = performance.now() - t0;
    if (measured) tickTimes.push(elapsed / BATCH);
    await resources.device.queue.onSubmittedWorkDone();
  }
  const stats = (values: number[]) => {
    const sorted = [...values].sort((a, b) => a - b);
    const sum = values.reduce((total, value) => total + value, 0);
    return {
      mean: +(sum / values.length).toFixed(4),
      p50: +sorted[Math.floor(sorted.length * 0.5)].toFixed(4),
      p95: +sorted[Math.floor(sorted.length * 0.95)].toFixed(4),
      max: +sorted[sorted.length - 1].toFixed(4),
    };
  };
  (window as unknown as { __bench: unknown }).__bench = {
    kind: benchKind,
    ticks,
    drawn,
    perTickMs: stats(tickTimes),
    cells: (surface.diagnostics() as unknown as { cols: number }).cols * rows,
    diagnostics: surface.diagnostics(),
  };
  document.title = "bench done";
}
