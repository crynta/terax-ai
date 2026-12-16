import "./load-adapted.mjs";
import { readFileSync } from "node:fs";
import { setTimeout } from "node:timers/promises";
const { TeraxGhostty } = await import("../../packages/ghostty-core/lib/adapted/index.ts");
import {
  COLS, ROWS, SCROLLBACK_LINES, SCROLLBACK_BYTES, unpackTicks,
} from "./workloads.mjs";

const [kind, countArg, warmupArg] = process.argv.slice(2);
const count = Number(countArg);
const warmup = Number(warmupArg);
const packed = readFileSync(0);
const ticks = unpackTicks(packed);
const wasm = readFileSync(
  new URL("../../packages/ghostty-core/adapted/ghostty-vt.wasm", import.meta.url),
);
const ghostty = await TeraxGhostty.loadBytes(Uint8Array.from(wasm).buffer);
global.gc();
const baseline = process.memoryUsage.rss();
const terminals = Array.from({ length: count }, () => {
  const terminal = ghostty.createTerminal(COLS, ROWS, {
    maxScrollbackBytes: SCROLLBACK_BYTES,
    maxScrollbackLines: SCROLLBACK_LINES,
  });
  terminal.setRenderFormat("gpu");
  return terminal;
});

function render(terminal) {
  const frame = terminal.updateGpuRenderState();
  for (const glyph of frame.newGlyphs) void glyph;
  terminal.acknowledgeGpuGlyphs();
}

if (kind === "history") {
  for (const terminal of terminals) {
    for (const tick of ticks) terminal.write(tick);
    render(terminal);
  }
  global.gc();
  console.log(JSON.stringify({
    retainedRows: terminals.map((terminal) => terminal.scrollbar().total - ROWS),
    rssBytes: process.memoryUsage.rss() - baseline,
    linearBytes: terminals.reduce((sum, terminal) => sum + terminal.instanceMemoryBytes, 0),
  }));
} else {
  // Echo one printable byte per measurement. The backspace only restores the
  // cursor for the next echo and runs outside its latency timer.
  const echo = kind === "echo";
  const inputs = echo ? ticks.map((tick) => tick.subarray(1)) : ticks;
  const resets = echo ? ticks.map((tick) => tick.subarray(0, 1)) : [];

  function processTicks(first, end) {
    const frameTimes = new Float64Array(echo ? 0 : end - first);
    const latencies = new Float64Array(echo ? (end - first) * count : 0);
    let samples = 0;
    let inputBytes = 0;
    const cpuStart = process.cpuUsage();
    for (let index = first; index < end; index += 1) {
      const input = inputs[index];
      const reset = resets[index];
      const tickStart = echo ? 0 : performance.now();
      for (const terminal of terminals) {
        if (reset) terminal.write(reset);
        const echoStart = echo ? performance.now() : 0;
        if (input.length) terminal.write(input);
        render(terminal);
        if (echo) latencies[samples++] = (performance.now() - echoStart) * 1_000;
      }
      if (!echo) frameTimes[index - first] = (performance.now() - tickStart) * 1_000;
      inputBytes += input.length * count;
    }
    const cpu = process.cpuUsage(cpuStart);
    return { cpuUs: cpu.user + cpu.system, inputBytes, latencies, frameTimes };
  }

  processTicks(0, warmup);
  // Give V8's background optimizing compiler time to finish before measuring.
  await setTimeout(75);
  const result = processTicks(warmup, ticks.length);
  console.log(JSON.stringify({
    ...result,
    latencies: Array.from(result.latencies),
    frameTimes: Array.from(result.frameTimes),
  }));
}
