import assert from "node:assert/strict";
import { test } from "node:test";
import { Credit, Output, streamRecords } from "./windows.ts";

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
