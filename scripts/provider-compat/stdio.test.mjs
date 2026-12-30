import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { Readable } from "node:stream";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { frames, stdioRun } from "./stdio.mjs";

test("the Node peer separates HTTP, acceptance and final receipts across restart", async () => {
  const report = await stdioRun();
  assert.equal(report.transport, "synthetic-stdio-v1");
  assert.equal(report.providerVersion, null);
  const { idle, busy, retry, cancel, refused, lost, reconnect } = report.cases;
  const consumed = (served) => ({ served, remaining: 0 });
  assert.deepEqual(report.http, {
    idle: consumed(2), busy: consumed(2), retry: consumed(3), cancel: consumed(2),
    refused: consumed(1), lostAndReconnect: consumed(3),
  });
  assert.equal(idle.acceptedTurns, 1);
  assert.equal(idle.delivery.extraCopies, 1);
  assert.equal(idle.delivery.acknowledgments, 1);
  assert.equal(idle.delivery.commandItemStarts, 1);
  assert.equal(busy.acceptedTurns, 0);
  assert.equal(busy.linkedEarlierTurns, 1);
  assert.equal(busy.delivery.acknowledgments, 1);
  assert.equal(retry.repeatedClientIds, 1);
  assert.equal(retry.missingStartReplies, 1);
  assert.equal(retry.acceptedTurns, 2);
  assert.equal(retry.delivery.acknowledgments, 2);
  assert.equal(retry.delivery.commandItemStarts, 2);
  assert.ok(cancel.order.includes("TurnInterruptResponse"));
  assert.deepEqual(cancel.acceptedOutcomes, ["interrupted"]);
  assert.equal(cancel.delivery.acknowledgments, 0);
  assert.equal(refused.delivery.refusals, 1);
  assert.equal(refused.delivery.commandItemStarts, 0);
  assert.equal(refused.delivery.acknowledgments, 0);
  assert.deepEqual(refused.acceptedOutcomes, ["failed"]);

  assert.equal(lost.acceptedTurns, 1);
  assert.equal(lost.missingStartReplies, 1);
  assert.equal(lost.unfinishedTurns, 1);
  assert.deepEqual(lost.outcomes, []);
  assert.equal(lost.delivery.acknowledgments, 0);
  assert.equal(lost.delivery.commandItemStarts, 1);
  assert.equal(reconnect.unmatchedReplies, 1);
  assert.equal(reconnect.unmappedTurns, 1);
  assert.equal(reconnect.acceptedTurns, 1);
  assert.deepEqual(reconnect.acceptedOutcomes, ["completed"]);
  assert.equal(reconnect.delivery.acknowledgments, 1);
  assert.equal(reconnect.delivery.commandItemStarts, 1);
  assert.deepEqual(reconnect.outcomes, ["completed", "completed"]);
  const stale = reconnect.order.indexOf("turn/completed");
  const start = reconnect.order.indexOf("commandItemStarted");
  const delivery = reconnect.order.indexOf("challengeAcknowledged");
  assert.ok(stale >= 0 && stale < start && start < delivery);
  assert.ok(delivery < reconnect.order.lastIndexOf("turn/completed"));
  assert.doesNotMatch(JSON.stringify(report), /fixture-|turn-\d|127\.0\.0\.1|[a-f0-9]{8}-|warmup/);
});

test("JSONL decoding bounds both pipes and handles split UTF-8 and coalesced frames", async () => {
  const decode = (...chunks) => Array.fromAsync(frames(Readable.from(chunks)));
  const bytes = Buffer.from('{"id":"é"}\r\n{}\n');
  assert.deepEqual(await decode(bytes.subarray(0, 8), bytes.subarray(8)), [{ id: "é" }, {}]);
  for (const bad of ["{}", "[]\n", "private\n", "{}\n".repeat(129), " ".repeat(65536) + "{}\n"]) {
    await assert.rejects(decode(Buffer.from(bad)), { message: "Unexpected fixture exchange" });
  }
  await assert.rejects(decode(Buffer.from([0xff])));
});

for (const [file, flag] of [["scenario.mjs", "--synthetic"], ["stdio.mjs", "--synthetic-stdio"]]) {
  test(`${file} rejects extra arguments without echoing them`, async () => {
    const path = fileURLToPath(new URL(file, import.meta.url));
    await assert.rejects(
      promisify(execFile)(process.execPath, [path, flag, "private"], {
        env: {}, windowsHide: true, timeout: 5000,
      }),
      { code: 2, stdout: "", stderr: `Expected ${flag}\n` },
    );
  });
}
