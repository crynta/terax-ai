import assert from "node:assert/strict";
import { test } from "node:test";
import { client, Credit, observeOverlap, Output, streamRecords } from "./windows.ts";

const alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const rows = Array.from({ length: 50 }, (_, index) => {
  const pattern = alphabet.repeat(2).slice(index, index + 46);
  return `~TX1:03:S:${String(index).padStart(6, "0")}:${pattern}~\r\n`;
});

async function parse(records: string[], slice: number) {
  const output = new Output(3);
  const encoder = new TextEncoder();
  output.onData(encoder.encode("\x1b[?25h~TX1:03:READY~\r\n"));
  await output.wait("Ready", 100);
  output.expect(streamRecords("S"));
  const bytes = encoder.encode(`${records.join("")}~TX1:03:END:S~\r\n`);
  for (let offset = 0; offset < bytes.length; offset += slice) {
    output.onData(bytes.subarray(offset, offset + slice));
  }
  await output.wait("Records", 100);
  return output.recordBytes;
}

test("records survive arbitrary read boundaries and console framing", async () => {
  for (const slice of [1, 37, 523, 32_768]) {
    assert.equal(await parse(rows, slice), 3200);
  }
});

test("one changed byte, a different terminal, or a duplicate cannot pass", async () => {
  const first = rows[0];
  const rest = rows.slice(1);
  await assert.rejects(parse([first.replace("ABCDE", "ABXDE"), ...rest], 7), /Wrong stream bytes/);
  await assert.rejects(parse([first.replace(":03:", ":04:"), ...rest], 7), /Wrong terminal/);
  await assert.rejects(parse([first, ...rows], 7), /Wrong stream bytes/);
});

test("out of order or incomplete records cannot pass", async () => {
  await assert.rejects(parse([rows[1], rows[0], ...rows.slice(2)], 17), /Wrong stream bytes/);
  await assert.rejects(parse(rows.slice(0, -1), 17), /Incomplete stream/);
});

test("the final exit cannot hide a partial record after BYE", async () => {
  const finish = async (tail: string, split = true) => {
    const output = new Output(3);
    const feed = (text: string) => output.onData(new TextEncoder().encode(text));
    feed("~TX1:03:READY~\r\n");
    output.expect((message) => message === "BYE");
    feed("~TX1:03:BYE~\r\n\x1b[?25h");
    if (split) {
      for (const byte of tail) feed(byte);
    } else {
      feed(tail);
    }
    output.onExit(3);
    await output.wait("Exit", 100, true);
  };
  await finish("");
  const next = "~TX1:03:READY~";
  for (let i = 1; i < next.length; i++) {
    await assert.rejects(finish(next.slice(0, i)), /Incomplete record/);
    const framed = `${next.slice(0, i)}\x1b[?25h`;
    await assert.rejects(finish(framed), /Incomplete record/);
    await assert.rejects(finish(framed, false), /Incomplete record/);
  }
});

function spinner(pane: number, restart = false) {
  const output = new Output(pane);
  const feed = (text: string) => {
    const tag = `:${String(pane).padStart(2, "0")}:`;
    output.onData(new TextEncoder().encode(text.replaceAll(":03:", tag)));
  };
  feed("~TX1:03:READY~\r\n");
  let first = true;
  return client(
    {
      id: 15 - pane,
      async write(command) {
        assert.equal(command, "s\r");
        const start = first || restart ? 0 : 25;
        feed(rows.slice(start, start + 25).join(""));
        feed(first ? "~TX1:03:MID:S~\r\n" : "~TX1:03:END:S~\r\n");
        first = false;
      },
      async resize() {},
      async close() {},
    },
    output,
  );
}

test("the midpoint requires ten live queues before all ten sequences resume", async () => {
  const terminals = Array.from({ length: 10 }, (_, index) => spinner(index + 3));
  const classes = Object.fromEntries(
    terminals.map(({ session, output }) => [session.id, output.pane === 3 ? "focused" : "hidden"]),
  );
  const observe = (sessions: unknown[], snapshot: Record<number, string> | null = classes) =>
    observeOverlap({ native: async () => ({ sessions, classes: snapshot }) }, terminals);
  await assert.rejects(observe([]), /midpoint/);
  const finish = await Promise.all(terminals.map((terminal) => terminal.firstHalf()));
  const live = terminals
    .map(({ session, output }) => ({
      id: session.id,
      sentBytes: output.bytes,
      closed: false,
      readerDone: false,
      readerFailed: false,
      drainTimedOut: false,
    }))
    .reverse();
  const overlap = await observe(live);
  assert.equal(overlap.length, 10);
  assert.deepEqual(overlap[0], { id: 12, pane: 3, frames: 25, class: "focused" });
  assert.deepEqual(overlap[9], { id: 3, pane: 12, frames: 25, class: "hidden" });
  await assert.rejects(observe(live.slice(1)), /concurrent/);
  for (const snapshot of [
    null,
    { ...classes, 3: "focused", 12: "hidden" },
    { ...classes, 12: "occluded" },
    Object.fromEntries(live.map(({ id }) => [id, "focused"])),
  ]) {
    await assert.rejects(observe(live, snapshot), /class/);
  }
  for (const bad of [
    { id: live[1].id },
    { closed: true },
    { readerDone: true },
    { readerFailed: true },
    { drainTimedOut: true },
    { sentBytes: live[0].sentBytes - 1 },
  ]) {
    await assert.rejects(observe([{ ...live[0], ...bad }, ...live.slice(1)]), /midpoint/);
  }
  const results = await Promise.all(finish.map((resume) => resume()));
  assert.equal(results.reduce((sum, item) => sum + item.received, 0), 32_000);
  await assert.rejects(observe(live), /midpoint/);
});

test("restarting the sequence at the midpoint fails", async () => {
  const resume = await spinner(3, true).firstHalf();
  await assert.rejects(resume(), /Wrong stream bytes/);
});

test("flood limits require evidence from active delivery", () => {
  const credit = new Credit(128);
  const row = { pendingBytes: 0, inFlightBytes: 0, inFlightChunks: 0, sentBytes: 128 };
  credit.observe(row);
  credit.observe({ ...row, sentBytes: 8192 });
  assert.throws(() => credit.report(), /active delivery/);
  credit.observe({ ...row, sentBytes: 8192, inFlightBytes: 4096, inFlightChunks: 2 });
  credit.observe({
    ...row,
    sentBytes: 9216,
    pendingBytes: 8192,
    inFlightBytes: 1024,
    inFlightChunks: 1,
  });
  assert.deepEqual(credit.report(), {
    activeSamples: 2,
    peakBytes: 9216,
    peakInFlight: 4096,
    peakChunks: 2,
  });
  for (const bad of [
    { pendingBytes: 1048577, inFlightBytes: 1048576 },
    { inFlightBytes: 1048577 },
    { inFlightChunks: 129 },
    { pendingBytes: -1 },
  ]) {
    assert.throws(() => credit.observe({ ...row, ...bad }), /credit/);
  }
});
