import assert from "node:assert/strict";
import { test } from "node:test";
import { Output, streamRecords } from "./windows.ts";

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
