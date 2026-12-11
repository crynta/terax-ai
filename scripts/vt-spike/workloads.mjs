export const COLS = 120;
export const ROWS = 40;
export const SCROLLBACK_LINES = 10_000;
export const SCROLLBACK_BYTES = 16 * 1024 * 1024;
export const HZ = 60;

const streaming = Array.from(
  { length: 1_024 },
  (_, index) => `\r\x1b[2Kagent ${index}: analyzing repository and streaming tokens`,
).join("");

const inkErase = `${"\x1b[2K\x1b[1A".repeat(12)}\x1b[2K\x1b[G`;
const ink = Array.from("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏", (spinner) =>
  inkErase +
  [
    `\x1b[1;36m${spinner}\x1b[0m \x1b[1mWorking\x1b[0m \x1b[2m(12s · esc to interrupt)\x1b[0m`,
    "",
    "\x1b[32m●\x1b[0m Read(\x1b[4msrc/modules/terminal/ghostty/AdaptedGhostty.bench.ts\x1b[0m)",
    "  \x1b[2m⎿ Read 214 lines\x1b[0m",
    "\x1b[32m●\x1b[0m Update(packages/ghostty-core/adapted/wasm/src/terax.zig)",
    "  \x1b[2m⎿ Updated with 118 additions and 12 removals\x1b[0m",
    "     \x1b[31m- const old = 1;\x1b[0m",
    "     \x1b[32m+ const next = 2; // 日本語のコメント\x1b[0m",
    "",
    "\x1b[38;5;240m╭──────────────────────────────────────────────────────────────────────╮\x1b[0m",
    "\x1b[38;5;240m│\x1b[0m > \x1b[7m \x1b[0m                                                                  \x1b[38;5;240m│\x1b[0m",
    "\x1b[38;5;240m╰──────────────────────────────────────────────────────────────────────╯\x1b[0m",
  ].map((line) => `\x1b[2K${line}\r\n`).join(""),
);

function logLine(line) {
  return `\x1b[32m${line}\x1b[0m agent output: analyzing repository and streaming tokens ${line * 7919}\r\n`;
}

export const cases = [
  "streaming", "one-row", "ink", "ink-identical", "unchanged", "one-line",
  "tui", "cat", "history", "echo",
];

export function timing(name) {
  switch (name) {
    case "streaming":
      return { warmup: 180, measured: 360 };
    case "one-line":
    case "tui":
    case "cat":
      return { warmup: 400, measured: 800 };
    case "history":
      return { warmup: 0, measured: 0 };
    default:
      return { warmup: 1_500, measured: 3_000 };
  }
}

export function workload(name, tickLimit) {
  const { warmup, measured } = timing(name);
  const ticks = tickLimit ?? warmup + measured;
  switch (name) {
    case "streaming":
      return Array(ticks).fill(streaming);
    case "one-row":
      return Array.from({ length: ticks }, (_, index) =>
        `\x1b[10;1Hagent frame ${index % 2 ? "B" : "A"}`,
      );
    case "ink":
      return Array.from({ length: ticks }, (_, index) => ink[index % ink.length]);
    case "ink-identical":
      return Array(ticks).fill(ink[0]);
    case "unchanged":
      return ["agent idle", ...Array(ticks - 1).fill("")];
    case "one-line":
      return Array.from({ length: ticks }, (_, index) => logLine(index % 64));
    case "tui":
      return Array.from({ length: ticks }, (_, index) => {
        const rows = Array.from({ length: ROWS }, (_, row) => {
          const item = `${String(index).padStart(3, "0")} ${String(row).padStart(2, "0")} ░ 日本語 │ `;
          const color = 31 + (index + row) % 7;
          return `\x1b[${row + 1};1H\x1b[${color}m${item.repeat(5)}\x1b[0m`;
        });
        return (index === 0 ? "\x1b[?1049h" : "") + rows.join("");
      });
    case "cat":
      return Array.from({ length: ticks }, (_, index) =>
        Array.from({ length: 64 }, (_, line) => logLine(index * 64 + line)).join(""),
      );
    case "history": {
      const lines = SCROLLBACK_LINES + ROWS - 1;
      return Array.from({ length: Math.ceil(lines / 64) }, (_, chunk) => {
        const start = chunk * 64;
        return Array.from(
          { length: Math.min(64, lines - start) },
          (_, line) => `history ${String(start + line).padStart(5, "0")}\r\n`,
        ).join("");
      });
    }
    case "echo":
      return Array.from(
        { length: ticks },
        (_, index) => (index % 2 ? "\ba" : "\bb"),
      );
    default:
      throw new Error(`Unknown workload: ${name}`);
  }
}

// A decoder can consume this in either language without any string encoding.
export function packTicks(ticks) {
  return Buffer.concat(ticks.map((tick) => {
    const bytes = Buffer.from(tick, "utf8");
    const length = Buffer.alloc(4);
    length.writeUInt32LE(bytes.length);
    return Buffer.concat([length, bytes]);
  }));
}

export function unpackTicks(packed) {
  const ticks = [];
  for (let offset = 0; offset < packed.length;) {
    const length = packed.readUInt32LE(offset);
    const start = offset + 4;
    offset = start + length;
    if (offset > packed.length) throw new Error("Truncated tick");
    ticks.push(packed.subarray(start, offset));
  }
  return ticks;
}
