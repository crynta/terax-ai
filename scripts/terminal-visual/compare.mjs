// Offline pixel tools for harness captures (raw RGBA + JSON sidecar).
//   node compare.mjs diff <dir> <a> <b> [out.png]     per-pixel diff of two captures
//   node compare.mjs png <dir> <name> [scale] [x y w h] export one capture (optionally cropped, upscaled)
//   node compare.mjs crisp <dir> <name>               edge sharpness / fractional-edge statistics
//   node compare.mjs check <dir> <name> [...]         pass or fail of the colors / icons / cursor / sprite checks (<name>.check.json)
//   node compare.mjs parity <dir> <glName> <gpuName>  WebGL and WebGPU captures of one pattern must match pixel for pixel
//   node compare.mjs grid <dir> <split> <single>      split-pane capture (grid.html) against one pane of the same size
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const [command, dir, ...rest] = process.argv.slice(2);

function positive(value) {
  return Number.isSafeInteger(value) && value > 0;
}

function load(name) {
  const meta = JSON.parse(fs.readFileSync(path.join(dir, `${name}.json`), "utf8"));
  const file = fs.realpathSync(path.join(dir, `${name}.rgba`));
  const rgba = fs.readFileSync(file);
  if (!positive(meta.width) || !positive(meta.height) || rgba.length !== meta.width * meta.height * 4) {
    throw new Error(`${name} needs a complete RGBA frame (${meta.width}x${meta.height}, got ${rgba.length} bytes)`);
  }
  return { file, meta, rgba, width: meta.width, height: meta.height };
}

function comparableFrames(first, second) {
  const a = load(first);
  const b = load(second);
  if (a.file === b.file) throw new Error("Provide two different captures");
  if (!Number.isFinite(a.meta.dpr) || a.meta.dpr <= 0 || a.meta.dpr !== b.meta.dpr) {
    throw new Error("Both captures must use the same device pixel ratio");
  }
  return [a, b];
}

function hasPattern(image, x = 0, y = 0, width = image.width, height = image.height) {
  const { rgba } = image;
  const first = (y * image.width + x) * 4;
  for (let row = 0; row < height; row += 1) {
    const start = first + row * image.width * 4;
    for (let i = start; i < start + width * 4; i += 4) {
      if (rgba[i] !== rgba[first] || rgba[i + 1] !== rgba[first + 1] || rgba[i + 2] !== rgba[first + 2]) return true;
    }
  }
  return false;
}

function crc32(buffer) {
  let crc = ~0;
  for (const byte of buffer) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return ~crc >>> 0;
}

function chunk(type, data) {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(type, 4, "ascii");
  const tail = Buffer.alloc(4);
  tail.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, tail]);
}

function writePng(file, width, height, rgba) {
  const rows = Buffer.alloc((width * 4 + 1) * height);
  for (let y = 0; y < height; y += 1) {
    rows[y * (width * 4 + 1)] = 0;
    rgba.copy(rows, y * (width * 4 + 1) + 1, y * width * 4, (y + 1) * width * 4);
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = 6;
  fs.writeFileSync(
    file,
    Buffer.concat([
      Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
      chunk("IHDR", header),
      chunk("IDAT", zlib.deflateSync(rows)),
      chunk("IEND", Buffer.alloc(0)),
    ]),
  );
}

function crop(image, x, y, w, h, scale) {
  const out = Buffer.alloc(w * scale * h * scale * 4);
  for (let oy = 0; oy < h * scale; oy += 1) {
    for (let ox = 0; ox < w * scale; ox += 1) {
      const from = ((y + Math.floor(oy / scale)) * image.width + x + Math.floor(ox / scale)) * 4;
      image.rgba.copy(out, (oy * w * scale + ox) * 4, from, from + 4);
    }
  }
  return { width: w * scale, height: h * scale, rgba: out };
}

if (command === "png") {
  const [name, scaleText = "1", ...box] = rest;
  const image = load(name);
  const scale = Number(scaleText);
  const [x, y, w, h] = box.length === 4 ? box.map(Number) : [0, 0, image.width, image.height];
  const out = crop(image, x, y, w, h, scale);
  const file = path.join(dir, `${name}${box.length ? "-crop" : ""}.png`);
  writePng(file, out.width, out.height, out.rgba);
  console.log(file);
} else if (command === "diff") {
  const [aName, bName, outName] = rest;
  const a = load(aName);
  const b = load(bName);
  if (a.width !== b.width || a.height !== b.height) {
    console.log(`size mismatch ${a.width}x${a.height} vs ${b.width}x${b.height}`);
    process.exit(1);
  }
  const out = Buffer.alloc(a.rgba.length);
  let different = 0;
  let maxDelta = 0;
  let sumDelta = 0;
  const histogram = new Array(8).fill(0);
  for (let pixel = 0; pixel < a.width * a.height; pixel += 1) {
    let delta = 0;
    for (let channel = 0; channel < 3; channel += 1) {
      delta = Math.max(delta, Math.abs(a.rgba[pixel * 4 + channel] - b.rgba[pixel * 4 + channel]));
    }
    if (delta > 0) different += 1;
    maxDelta = Math.max(maxDelta, delta);
    sumDelta += delta;
    histogram[Math.min(7, Math.ceil(Math.log2(delta + 1)))] += 1;
    const level = Math.min(255, delta * 8);
    out[pixel * 4] = level;
    out[pixel * 4 + 1] = delta > 0 ? 40 : 0;
    out[pixel * 4 + 2] = delta > 0 ? 80 : 0;
    out[pixel * 4 + 3] = 255;
  }
  const total = a.width * a.height;
  console.log(
    JSON.stringify({
      pixels: total,
      different,
      differentPercent: +((different / total) * 100).toFixed(4),
      maxDelta,
      meanDelta: +(sumDelta / total).toFixed(5),
      deltaHistogramLog2: histogram,
    }),
  );
  if (outName) writePng(path.join(dir, outName), a.width, a.height, out);
} else if (command === "crisp") {
  // Fraction of horizontal glyph-edge transitions that land on a single pixel
  // step (crisp) versus smeared over several partially covered pixels.
  const [name] = rest;
  const image = load(name);
  let steps = 0;
  let partial = 0;
  for (let y = 0; y < image.height; y += 1) {
    for (let x = 1; x < image.width; x += 1) {
      const i = (y * image.width + x) * 4;
      const j = i - 4;
      const g1 = image.rgba[i + 1];
      const g0 = image.rgba[j + 1];
      if (Math.abs(g1 - g0) > 24) {
        steps += 1;
        const next = x + 1 < image.width ? image.rgba[i + 5] : g1;
        if (Math.abs(next - g1) > 24) partial += 1;
      }
    }
  }
  console.log(JSON.stringify({ steps, multiPixelRamps: partial }));
} else if (command === "grid") {
  const [split, single] = comparableFrames(...rest);
  if (split.meta.panes.length < 2 || single.meta.panes.length !== 1) {
    throw new Error("Compare a split with a single reference pane");
  }
  const reference = single.meta.panes[0];
  const cellW = split.meta.cell.width;
  const cellH = split.meta.cell.height;
  const [cr, cg, cb] = split.meta.clear;
  const isClear = (rgba, offset) => rgba[offset] === cr && rgba[offset + 1] === cg && rgba[offset + 2] === cb;
  const matchesHost = ({ viewport: v, host: h }) =>
    v.x === h.x && v.y === h.y && v.width === h.width && v.height === h.height;
  if (!matchesHost(reference)) throw new Error("Reference viewport does not match its host");
  if (![cr, cg, cb].every((v, i) => Number.isInteger(v) && v >= 0 && v <= 255 && single.meta.clear[i] === v)) {
    throw new Error("Both grids must use the same clear colour");
  }
  const covered = new Uint8Array(split.width * split.height);
  const report = { panes: [], outsideNotClear: 0, abutting: [], referenceSize: `${reference.cols}x${reference.rows}` };
  const referenceWidth = reference.cols * cellW;
  const referenceHeight = reference.rows * cellH;
  for (const image of [single, split]) {
    if (image.meta.dividers.length !== image.meta.panes.length - 1) {
      throw new Error("Expected one divider for each split");
    }
    if (image.meta.cell.width !== cellW || image.meta.cell.height !== cellH || !positive(cellW) || !positive(cellH)) {
      throw new Error("Both grids must use the same cell size");
    }
    for (const { viewport, cols, rows } of image.meta.panes) {
      const { x, y, width, height } = viewport;
      if (![x, y, width, height].every(Number.isSafeInteger) || x < 0 || y < 0 ||
          !positive(cols) || !positive(rows) || cols * cellW > width || rows * cellH > height ||
          x + width > image.width || y + height > image.height) {
        throw new Error("The frame must contain each viewport and its grid");
      }
    }
  }
  if (!hasPattern(single, reference.viewport.x, reference.viewport.y, referenceWidth, referenceHeight)) {
    throw new Error("No pattern in the reference grid");
  }
  for (const [index, pane] of split.meta.panes.entries()) {
    const { x, y } = pane.viewport;
    const width = pane.cols * cellW;
    const height = pane.rows * cellH;
    let differing = 0;
    if (width !== referenceWidth || height !== referenceHeight) {
      report.panes.push({ index, sizeMismatch: `${pane.cols}x${pane.rows}` });
      continue;
    }
    const full = pane.viewport.width === reference.viewport.width && pane.viewport.height === reference.viewport.height;
    const compareWidth = Math.min(pane.viewport.width, reference.viewport.width);
    const compareHeight = Math.min(pane.viewport.height, reference.viewport.height);
    for (let row = 0; row < compareHeight; row += 1) {
      for (let col = 0; col < compareWidth; col += 1) {
        const a = ((y + row) * split.width + x + col) * 4;
        const b = ((reference.viewport.y + row) * single.width + reference.viewport.x + col) * 4;
        if (split.rgba[a] !== single.rgba[b] || split.rgba[a + 1] !== single.rgba[b + 1] ||
            split.rgba[a + 2] !== single.rgba[b + 2]) differing += 1;
      }
    }
    const v = pane.viewport;
    report.panes.push({
      index,
      rect: v,
      grid: `${width}x${height}`,
      compared: full ? "rectangle" : "shared rectangle",
      differingPixels: differing,
      viewportIsHostBox: matchesHost(pane),
    });
    for (let row = 0; row < v.height; row += 1) for (let col = 0; col < v.width; col += 1) {
      const pixel = (v.y + row) * split.width + v.x + col;
      if (covered[pixel]) throw new Error(`Pane ${index} overlaps another viewport`);
      covered[pixel] = 1;
    }
  }
  for (let pixel = 0; pixel < split.width * split.height; pixel += 1) {
    if (covered[pixel]) continue;
    if (!isClear(split.rgba, pixel * 4)) report.outsideNotClear += 1;
  }
  // Panes and the dividers between them must meet edge to edge.
  for (const divider of split.meta.dividers) {
    const vertical = divider.height > divider.width;
    const before = split.meta.panes
      .map((p) => p.host)
      .filter((h) => (vertical ? h.x + h.width === divider.x && h.y < divider.y + divider.height && h.y + h.height > divider.y : h.y + h.height === divider.y && h.x < divider.x + divider.width && h.x + h.width > divider.x));
    const after = split.meta.panes
      .map((p) => p.host)
      .filter((h) => (vertical ? h.x === divider.x + divider.width && h.y < divider.y + divider.height && h.y + h.height > divider.y : h.y === divider.y + divider.height && h.x < divider.x + divider.width && h.x + h.width > divider.x));
    report.abutting.push({ divider, before: before.length, after: after.length });
  }
  const bad =
    report.panes.some((p) => p.sizeMismatch || p.differingPixels > 0 || p.viewportIsHostBox === false) ||
    report.outsideNotClear > 0 ||
    report.abutting.some((d) => d.before === 0 || d.after === 0);
  console.log(JSON.stringify(report, null, 1));
  console.log(bad ? "GRID CHECK FAILED" : "GRID CHECK PASSED");
  process.exit(bad ? 1 : 0);
} else if (command === "check") {
  if (!rest.length) throw new Error("Name at least one visual check");
  let failed = false;
  for (const name of rest) {
    const report = JSON.parse(fs.readFileSync(path.join(dir, `${name}.check.json`), "utf8"));
    const { seams, expected } = report;
    const failures = [...(report.failures ?? [])];
    if (seams) {
      if (!positive(seams.boundaries)) failures.push("No sprite boundaries checked");
      if (seams.brokenBoundaries !== 0) failures.push(`Broken sprite boundaries: ${seams.brokenBoundaries ?? "unknown"}`);
      if (expected !== null) {
        if (!positive(expected?.pixels) || !Number.isFinite(expected.maxDelta)) {
          failures.push("Incomplete sprite comparison");
        } else if (expected.mismatched !== 0) {
          failures.push(`Mismatched sprite pixels: ${expected.mismatched ?? "unknown"}`);
        }
      }
    } else if (report.ok !== true || !positive(report.checked)) {
      if (!failures.length) failures.push("Missing or failed glyph check");
    }
    const ok = report.ok !== false && failures.length === 0;
    failed ||= !ok;
    const count = seams ? `boundaries checked ${seams.boundaries}` : `glyphs checked ${report.checked ?? 0}`;
    console.log(`${ok ? "PASS" : "FAIL"} ${name} (${report.pattern ?? "sprites"}, ${report.renderer}, dpr ${report.dpr}, cell ${report.cell}, ${count})`);
    for (const failure of failures) console.log(`  ${failure}`);
  }
  process.exit(failed ? 1 : 0);
} else if (command === "parity") {
  const [glName, gpuName] = rest;
  const [a, b] = comparableFrames(glName, gpuName);
  const tagged = [a, b].some(({ meta }) => "renderer" in meta || "pattern" in meta);
  if (tagged) {
    const renderers = new Set([a.meta.renderer, b.meta.renderer]);
    if (!renderers.has("webgl") || !renderers.has("webgpu") ||
        typeof a.meta.pattern !== "string" || !a.meta.pattern || a.meta.pattern !== b.meta.pattern) {
      throw new Error("Compare WebGL and WebGPU captures of the same pattern");
    }
    if (a.meta.pattern !== "empty" && (!hasPattern(a) || !hasPattern(b))) {
      throw new Error("A solid frame cannot verify this pattern");
    }
  }
  if (a.width !== b.width || a.height !== b.height) {
    console.log(`PARITY FAILED: size ${a.width}x${a.height} vs ${b.width}x${b.height}`);
    process.exit(1);
  }
  let different = 0;
  let maxDelta = 0;
  for (let pixel = 0; pixel < a.width * a.height; pixel += 1) {
    let delta = 0;
    for (let channel = 0; channel < 3; channel += 1) {
      delta = Math.max(delta, Math.abs(a.rgba[pixel * 4 + channel] - b.rgba[pixel * 4 + channel]));
    }
    if (delta > 1) different += 1;
    maxDelta = Math.max(maxDelta, delta);
  }
  const label = tagged ? "PARITY" : "PIXELS ONLY (renderer and pattern unknown)";
  console.log(`${label} ${different === 0 ? "PASSED" : "FAILED"} ${glName} vs ${gpuName}: ${different} px differ by more than 1 (max ${maxDelta}) at dpr ${a.meta.dpr}`);
  process.exit(different === 0 ? 0 : 1);
} else {
  console.error("usage: compare.mjs diff|png|crisp|check|parity|grid <dir> ...");
  process.exit(2);
}
