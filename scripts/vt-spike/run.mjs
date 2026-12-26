import { spawnSync } from "node:child_process";
import { statSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  cases, COLS, HZ, packTicks, ROWS, SCROLLBACK_BYTES, SCROLLBACK_LINES,
  timing, workload,
} from "./workloads.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
process.chdir(root);
const native = resolve(
  process.env.CARGO_TARGET_DIR ?? "src-tauri/target",
  process.platform === "win32" ? "release/examples/vt_spike.exe" : "release/examples/vt_spike",
);
const runs = 5;
const requested = process.argv.slice(2);
const equivalence = requested.length === 1 && requested[0] === "--equivalence";
const selected = equivalence ? [] : requested.length ? requested : cases;
for (const kind of selected) {
  if (!cases.includes(kind)) throw new Error(`Unknown workload: ${kind}`);
}

function run(command, args, options) {
  const result = spawnSync(command, args, options);
  if (result.error) throw result.error;
  if (result.status !== 0) {
    if (result.stderr) process.stderr.write(result.stderr);
    throw new Error(`${command} failed: ${result.status ?? result.signal}`);
  }
  return result.stdout;
}

run("rustup", [
  "run", "1.98.1", "cargo", "build", "--locked", "--release",
  "--manifest-path", "src-tauri/Cargo.toml", "-p", "terax-vt", "--example", "vt_spike",
], { stdio: "inherit" });

if (equivalence) {
  if (!statSync(native, { throwIfNoEntry: false })?.isFile()) {
    throw new Error(`Missing native VT example after build: ${native}`);
  }
  run(process.execPath, [
    "node_modules/vitest/vitest.mjs", "run", "--root", "web", "--configLoader", "runner",
    "--reporter=default", `--reporter=${resolve(root, "scripts/vt-spike/require-equivalence.mjs")}`,
    "web/src/features/terminal/ghostty/tests/NativeVtEquivalence.test.ts",
  ], {
    env: { ...process.env, TERAX_VT_SPIKE_BIN: native },
    stdio: "inherit",
  });
  process.exit(0);
}

function sample(engine, mode, count, input, warmup) {
  const options = { input, encoding: "utf8", maxBuffer: 4 * 1024 * 1024 };
  if (engine === "wasm") {
    return JSON.parse(run(process.execPath, [
      "--experimental-transform-types", "--disable-warning=ExperimentalWarning",
      "--expose-gc", "scripts/vt-spike/wasm.mjs", mode, String(count), String(warmup),
    ], options));
  }
  return JSON.parse(run(native, [
    mode, count, COLS, ROWS, SCROLLBACK_LINES, SCROLLBACK_BYTES, warmup,
  ].map(String), options));
}

function percentile(sorted, fraction) {
  const index = (sorted.length - 1) * fraction;
  const lower = Math.floor(index);
  return sorted[lower] + (sorted[Math.ceil(index)] - sorted[lower]) * (index - lower);
}

function stats(values, decimals = 2) {
  const sorted = values.toSorted((a, b) => a - b);
  const format = (value) => value.toFixed(decimals);
  return `${format(percentile(sorted, 0.5))} [${format(sorted[0])}–${format(sorted.at(-1))}]`;
}

const mib = (reads, field, count) => stats(reads.map((read) => read[field] / count / 2 ** 20));
console.log(`Median [min–max] across ${runs} independent processes per configuration.`);
console.log(`Grid ${COLS}×${ROWS}; wire rates at virtual ${HZ} Hz.`);
console.log("WASM renders in place and consumes glyph deltas. Native bridge CPU excludes the transport encoder except in the explicit +encode column and echo latency.");

for (const name of selected) {
  const { warmup, measured } = timing(name);
  console.log(`\n${name}${measured ? ` (${warmup} warmup, ${measured} measured ticks)` : ""}`);
  if (name === "history") {
    console.log("| Panes | WASM RSS MiB/pane | Native RSS MiB/pane | WASM linear MiB/pane | Retained rows/pane WASM / native |");
    console.log("|---:|---:|---:|---:|---:|");
  } else if (name === "echo") {
    console.log("| Panes | WASM median µs | Native median µs | WASM p95 µs | Native p95 µs |");
    console.log("|---:|---:|---:|---:|---:|");
  } else {
    const unit = name === "unchanged" ? "µs/tick/pane" : "ms/MB";
    console.log(`| Panes | WASM CPU ${unit} | Native CPU ${unit} | Native +encode CPU ${unit} | WASM p95 tick µs | Native +encode p95 tick µs | Native mean bytes/frame/pane | Native bytes/s all panes |`);
    console.log("|---:|---:|---:|---:|---:|---:|---:|---:|");
  }
  const input = packTicks(workload(name));
  for (const count of [1, 4, 10]) {
    const wasm = [];
    const packed = [];
    const bridge = [];
    const separateEncode = name !== "history" && name !== "echo";
    for (let index = 0; index < runs; index += 1) {
      // Alternate execution order to reduce any scheduling or thermal bias.
      if (index % 2 === 0) wasm.push(sample("wasm", name, count, input, warmup));
      packed.push(sample("native", separateEncode ? "wire" : name, count, input, warmup));
      if (separateEncode) bridge.push(sample("native", "bridge", count, input, warmup));
      if (index % 2 !== 0) wasm.push(sample("wasm", name, count, input, warmup));
    }

    const time = (reads, field, p) => stats(reads.map((read) =>
      percentile(read[field].toSorted((a, b) => a - b), p),
    ));
    if (name === "history") {
      const rows = (reads) => stats(reads.flatMap((read) => read.retainedRows), 0);
      console.log(`| ${count} | ${mib(wasm, "rssBytes", count)} | ${mib(packed, "rssBytes", count)} | ${mib(wasm, "linearBytes", count)} | ${rows(wasm)} / ${rows(packed)} |`);
    } else if (name === "echo") {
      console.log(`| ${count} | ${time(wasm, "latencies", 0.5)} | ${time(packed, "latencies", 0.5)} | ${time(wasm, "latencies", 0.95)} | ${time(packed, "latencies", 0.95)} |`);
    } else {
      if ([...wasm, ...packed, ...bridge].some((read) => read.inputBytes !== wasm[0].inputBytes)) {
        throw new Error("Terminal inputs diverged");
      }
      const cpu = (reads) => stats(reads.map((read) =>
        name === "unchanged" ? read.cpuUs / measured / count : 1_000 * read.cpuUs / read.inputBytes,
      ));
      const frame = stats(packed.map((read) => read.wireBytes / measured / count), 0);
      const rate = stats(packed.map((read) => read.wireBytes / measured * HZ), 0);
      console.log(`| ${count} | ${cpu(wasm)} | ${cpu(bridge)} | ${cpu(packed)} | ${time(wasm, "frameTimes", 0.95)} | ${time(packed, "frameTimes", 0.95)} | ${frame} | ${rate} |`);
    }
  }
}
