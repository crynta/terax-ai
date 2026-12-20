import { invoke } from "@tauri-apps/api/core";
import type { Driver } from "./scenarios";

type Session = Awaited<ReturnType<Driver["openPty"]>>;
type Match = (message: string) => boolean;
const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const idleMs = 35_000;

function check(ok: unknown, reason: string): asserts ok {
  if (!ok) throw new Error(reason);
}

async function bounded<T>(task: Promise<T>, ms: number, label: string) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error(`${label} timed out`)), ms);
    });
    return await Promise.race([task, timeout]);
  } finally {
    clearTimeout(timer);
  }
}

function exact(expected: string): Match {
  return (value) => {
    check(value === expected, "Unexpected child response");
    return true;
  };
}

const frameCount = (kind: "S" | "F") => (kind === "S" ? 50 : 65_536);

export function streamRecords(kind: "S" | "F"): Match {
  const expected = frameCount(kind);
  let frames = 0;
  return (value) => {
    if (value === `END:${kind}`) {
      check(frames === expected, "Incomplete stream");
      return true;
    }
    const start = frames % alphabet.length;
    const body = (alphabet.slice(start) + alphabet.slice(0, start)).slice(0, 46);
    const sequence = String(frames).padStart(6, "0");
    check(
      frames < expected && value === `${kind}:${sequence}:${body}`,
      "Wrong stream bytes or order",
    );
    frames++;
    return false;
  };
}

export class Output {
  private readonly decoder = new TextDecoder("latin1");
  private readonly prefix: string;
  private tail = "";
  private failure?: Error;
  private wake?: () => void;
  private match?: Match = exact("READY");
  private receivedAt = 0;
  bytes = 0;
  recordBytes = 0;
  replay?: Set<string>;
  exitCode?: number;
  last = "";

  constructor(leaf: number) {
    this.prefix = `~TX1:${String(leaf).padStart(2, "0")}:`;
  }

  stop() {
    this.failure ??= new Error("Terminal closed");
    this.wake?.();
  }

  expect(match: Match) {
    if (this.failure) throw this.failure;
    check(!this.match, "Overlapping child requests");
    this.match = match;
  }

  onData = (bytes: Uint8Array) => {
    if (this.failure) return;
    this.bytes += bytes.byteLength;
    try {
      const text = this.tail + this.decoder.decode(bytes);
      let cursor = 0;
      for (;;) {
        const start = text.indexOf("~TX1:", cursor);
        if (start < 0) {
          this.tail = text.slice(Math.max(cursor, text.length - 4));
          return;
        }
        const end = text.indexOf("~", start + 5);
        if (end < 0) {
          check(text.length - start < 64, "Overlong record");
          this.tail = text.slice(start);
          return;
        }
        check(text.startsWith(this.prefix, start), "Wrong terminal");
        const message = text.slice(start + this.prefix.length, end);
        cursor = end + 1;
        if (this.replay?.has(message)) continue;
        check(this.match, "Unexpected duplicate record");
        if (this.match(message)) {
          this.match = undefined;
          this.last = message;
          this.receivedAt = performance.now();
          this.wake?.();
        } else {
          this.recordBytes += end - start + 1;
        }
      }
    } catch (error) {
      this.failure = error as Error;
      this.wake?.();
    }
  };

  onExit = (code: number) => {
    if (this.last !== "BYE" || code !== 3) {
      this.failure ??= new Error("Child exited before its final record or with the wrong code");
    }
    this.exitCode = code;
    this.wake?.();
  };

  async wait(label: string, ms = 10_000, exit = false) {
    const until = performance.now() + ms;
    while (!this.failure && (this.match || (exit && this.exitCode === undefined))) {
      const pending = new Promise<void>((resolve) => {
        this.wake = resolve;
      });
      try {
        await bounded(pending, until - performance.now(), label);
      } finally {
        this.wake = undefined;
      }
    }
    if (this.failure) throw this.failure;
    return this.receivedAt;
  }
}

function client(session: Session, output: Output) {
  async function request(input: string, match: Match, ms = 10_000) {
    output.expect(match);
    const start = performance.now();
    await bounded(session.write(`${input}\r`), 5000, "Input");
    return (await output.wait("Response", ms, input === "q")) - start;
  }

  async function stream(kind: "S" | "F") {
    const before = output.recordBytes;
    const elapsed = await request(
      kind.toLowerCase(),
      streamRecords(kind),
      kind === "S" ? 30_000 : 90_000,
    );
    const received = output.recordBytes - before;
    const expected = frameCount(kind) * 64;
    check(received === expected, "Wrong record byte count");
    return { frames: received / 64, seconds: elapsed / 1000, received, expected, exact: true };
  }

  async function resize() {
    await request("z", exact("Z:0:100x30"));
    output.replay = new Set(["READY", output.last]);
    await bounded(session.resize(132, 42), 5000, "Resize");
    for (let index = 1; index <= 10; index++) {
      await sleep(150);
      const tag = `Z:${index}:`;
      await request(
        "z",
        (value) => {
          check(
            value === `${tag}132x42` || value === `${tag}100x30`,
            "Unexpected console dimensions",
          );
          return true;
        },
        2000,
      );
      if (output.last === `${tag}132x42`) return { before: "100x30", after: "132x42" };
      output.replay.add(output.last);
    }
    throw new Error("Console size did not change");
  }

  return {
    session,
    output,
    resize,
    stream,
    echo: (index: number) => {
      const token = String(index).padStart(3, "0");
      return request(`e${token}`, exact(`E:${token}`));
    },
    quit: () => request("q", exact("BYE")),
  };
}

type Client = ReturnType<typeof client>;

type Host = { driver: Driver; childrenExited: number };

async function waitChildren(host: Host, expected: number) {
  const count = await bounded(invoke<number>("smoke_wait_children"), 7500, "Child exit");
  check(count === expected, "Unexpected child count after close");
  host.childrenExited += count;
}

async function usingPtys<T>(
  host: Host,
  first: number,
  count: number,
  run: (terminals: Client[]) => Promise<T>,
) {
  const { driver } = host;
  const owned = new Map<Session, Output>();
  let closed = false;
  try {
    const opening = Array.from({ length: count }, async (_, index) => {
      const leaf = first + index;
      driver.setPresentation?.(leaf, index === 0, index === 0);
      const output = new Output(leaf);
      const session = await driver.openPty(100, 30, output, undefined, false, undefined, leaf);
      if (closed) {
        await session.close();
        throw new Error("Opened after teardown");
      }
      owned.set(session, output);
      await output.wait("Ready", 20_000);
      return client(session, output);
    });
    const terminals = await bounded(Promise.all(opening), 45_000, "Opening terminals");
    return await run(terminals);
  } finally {
    closed = true;
    const closing = Array.from(owned, async ([session, output]) => {
      output.stop();
      await session.close();
    });
    await bounded(Promise.all(closing), 10_000, "Closing terminals");
    if (owned.size) await waitChildren(host, owned.size);
  }
}

const native = (driver: Driver) => bounded(driver.native(), 5000, "Diagnostics");

async function interactive(driver: Driver, terminal: Client) {
  const samples: number[] = [];
  for (let i = 0; i < 60; i++) {
    const visible = !document.hidden;
    const latency = await terminal.echo(i);
    if (visible && !document.hidden) samples.push(latency);
    await sleep(20);
  }
  check(samples.length, "No visible echo samples");
  samples.sort((a, b) => a - b);
  const at = (p: number) => Number(samples[Math.ceil(p * samples.length) - 1].toFixed(2));
  const before = (await native(driver)).hub?.keepalives;
  await sleep(idleMs);
  const after = (await native(driver)).hub?.keepalives;
  check(before !== undefined && after !== undefined && after > before, "Missing idle keepalive");
  const resumedMs = await terminal.echo(60);
  await terminal.quit();
  return {
    echo: true,
    exitCode: terminal.output.exitCode,
    exitAfterOutput: true,
    keystrokeEchoMs: {
      n: samples.length,
      p50: at(0.5),
      p95: at(0.95),
      max: at(1),
      skippedWhileHidden: 60 - samples.length,
    },
    idle: { idleMs, resumedMs, keepalives: after - before },
  };
}

type Queue = {
  pendingBytes: number;
  inFlightBytes: number;
  inFlightChunks: number;
  sentBytes: number;
};

export class Credit {
  private readonly start: number;
  private activeSamples = 0;
  private peakBytes = 0;
  private peakInFlight = 0;
  private peakChunks = 0;

  constructor(start: number) {
    this.start = start;
  }

  observe({ pendingBytes, inFlightBytes, inFlightChunks, sentBytes }: Queue) {
    const total = pendingBytes + inFlightBytes;
    check(
      [pendingBytes, inFlightBytes, inFlightChunks, sentBytes].every(
        (n) => Number.isSafeInteger(n) && n >= 0,
      ) &&
        total <= 2 * 1024 * 1024 &&
        inFlightBytes <= 1024 * 1024 &&
        inFlightChunks <= 128,
      "Invalid output credit",
    );
    if (sentBytes > this.start && total > 0) this.activeSamples++;
    this.peakBytes = Math.max(this.peakBytes, total);
    this.peakInFlight = Math.max(this.peakInFlight, inFlightBytes);
    this.peakChunks = Math.max(this.peakChunks, inFlightChunks);
  }

  report() {
    check(this.activeSamples, "Could not observe credit during active delivery");
    const { activeSamples, peakBytes, peakInFlight, peakChunks } = this;
    return { activeSamples, peakBytes, peakInFlight, peakChunks };
  }
}

async function flood(driver: Driver, terminal: Client) {
  const sample = async () => {
    const sessions = (await native(driver)).sessions as Array<
      Queue & { id: number; readerFailed: boolean; drainTimedOut: boolean }
    >;
    const row = sessions.find((item) => item.id === terminal.session.id);
    check(
      row && row.readerFailed === false && row.drainTimedOut === false,
      "Missing or failed flood terminal",
    );
    return row;
  };
  const credit = new Credit((await sample()).sentBytes);
  let running = true;
  const transfer = terminal.stream("F").finally(() => {
    running = false;
  });
  const inspect = async () => {
    while (running) {
      credit.observe(await sample());
      if (running) await sleep(20);
    }
  };
  const [result] = await Promise.all([transfer, inspect()]);
  await terminal.quit();
  return [{ ...result, deliveredBytes: terminal.output.bytes, credit: credit.report() }];
}

export async function run(driver: Driver, resumed: Record<string, unknown> | null) {
  const probeGate = driver.probeGate;
  check(driver.setPresentation && probeGate, "Windows smoke requires the multiplexed driver");
  const host = { driver, childrenExited: 0 };
  if (resumed) {
    check(resumed.childrenExited === 13, "Missing child exit evidence before reload");
    host.childrenExited = resumed.childrenExited;
    const orphansReaped = await bounded(invoke<number>("pty_close_all"), 10_000, "Reaping orphans");
    check(orphansReaped === 1, "Expected one orphan after reload");
    await waitChildren(host, orphansReaped);
    await usingPtys(host, 15, 1, ([fresh]) => fresh.echo(81));
    const sessionsAtEnd = (await native(driver)).sessions.length;
    check(sessionsAtEnd === 0, "Sessions still open after reload");
    return {
      ...resumed,
      reload: { orphansReaped, echoAfterReload: true },
      childrenExited: host.childrenExited,
      sessionsAtEnd,
    };
  }

  const echo = await usingPtys(host, 1, 1, ([terminal]) => interactive(driver, terminal));
  const resize = await usingPtys(host, 2, 1, ([terminal]) => terminal.resize());
  const streams = await usingPtys(host, 3, 10, async (terminals) => {
    const results = await Promise.all(terminals.map((terminal) => terminal.stream("S")));
    await Promise.all(terminals.map((terminal) => terminal.quit()));
    return {
      complete: true,
      streams: results.length,
      framesPerStream: results[0].frames,
      deliveredBytes: results.reduce((sum, item) => sum + item.received, 0),
    };
  });
  const before = (await native(driver)).hub?.dataBytes;
  const runs = await usingPtys(host, 13, 1, ([terminal]) => flood(driver, terminal));
  const end = await native(driver);
  check(
    end.sessions.length === 0 && end.hub?.failedFrames === 0,
    "Transport failed or leaked sessions",
  );
  check(
    before !== undefined && end.hub.dataBytes - before === runs[0].deliveredBytes,
    "Hub byte count mismatch",
  );

  return usingPtys(host, 14, 1, async () => {
    const gate = await bounded(probeGate(), 30_000, "Transport admission");
    const result = {
      transport: driver.name,
      childrenExited: host.childrenExited,
      ...echo,
      resize,
      oneFocusedNineHidden: streams,
      flood: runs,
      sessionsLeftOpen: end.sessions.length,
      failedFrames: end.hub?.failedFrames,
      gate,
    };
    sessionStorage.setItem("pty-smoke", JSON.stringify(result));
    location.reload();
    return await bounded(new Promise<never>(() => {}), 20_000, "Reload");
  });
}
