import assert from "node:assert/strict";
import { request } from "node:http";
import test from "node:test";
import { withCodexFixture } from "./fixture.mjs";
import { codexTrace } from "./codex.mjs";
import { syntheticRun, syntheticStreamReset } from "./scenario.mjs";

test("the opt-in fake transport reports only repeatable, connection-local facts", async () => {
  const report = await syntheticRun();
  assert.deepEqual(report, await syntheticRun());
  assert.equal(report.transport, "synthetic-v1");
  assert.equal(report.providerVersion, null);
  assert.deepEqual(report.http, { served: 11, remaining: 0 });
  const { idle, busy, retry, cancel, refused, streamReset, freshStream, freshTrace } = report.cases;
  assert.equal(idle.acceptedTurns, 1);
  assert.deepEqual(idle.delivery, {
    requests: 1, extraCopies: 1, commandItemStarts: 1, acknowledgments: 1, replays: 0, refusals: 0,
  });
  assert.equal(busy.acceptedTurns, 0);
  assert.equal(busy.linkedEarlierTurns, 1);
  assert.equal(busy.delivery.acknowledgments, 1);
  assert.equal(retry.acceptedTurns, 2);
  assert.equal(retry.repeatedClientIds, 1);
  assert.equal(retry.missingStartReplies, 1);
  assert.equal(retry.delivery.extraCopies, 0);
  assert.equal(retry.delivery.commandItemStarts, 2);
  assert.equal(retry.delivery.acknowledgments, 2);
  assert.deepEqual(cancel.acceptedOutcomes, ["interrupted"]);
  assert.equal(cancel.delivery.acknowledgments, 0);
  assert.equal(refused.delivery.refusals, 1);
  assert.equal(refused.delivery.commandItemStarts, 0);
  assert.deepEqual(refused.order.slice(-3), [
    "item/commandExecution/requestApproval", "commandApprovalDeclined", "turn/completed",
  ]);
  assert.equal(streamReset.unfinishedTurns, 1);
  assert.deepEqual(streamReset.acceptedOutcomes, []);
  assert.equal(freshStream.unmatchedReplies, 1);
  assert.equal(freshStream.acceptedTurns, 0);
  assert.equal(freshTrace.acceptedTurns, 1);
  assert.equal(freshTrace.delivery.acknowledgments, 1);
  assert.doesNotMatch(JSON.stringify(report), /fixture-|turn-1|127\.0\.0\.1|[a-f0-9]{8}-/);
});

test("an abrupt in-memory stream close leaves a lost reply on its original trace", async () => {
  const { streamReset, freshStream } = await syntheticStreamReset();
  assert.equal(streamReset.acceptedTurns, 1);
  assert.equal(streamReset.missingStartReplies, 1);
  assert.equal(streamReset.unfinishedTurns, 1);
  assert.deepEqual(streamReset.acceptedOutcomes, []);
  assert.deepEqual(streamReset.order, ["turn/start", "turn/started", "item/started"]);
  assert.equal(freshStream.unmatchedReplies, 1);
  assert.equal(freshStream.startRequests, 0);
  assert.equal(freshStream.acceptedTurns, 0);
  assert.deepEqual(freshStream.outcomes, ["completed"]);
  assert.deepEqual(freshStream.acceptedOutcomes, []);
  assert.equal(freshStream.delivery.acknowledgments, 0);
});

const threadId = "private-thread";
const turnId = "private-turn";
const challenge = "private-worker-value";
const input = (text) => [{ type: "text", text }];
const start = (text) => ({ id: 1, method: "turn/start", params: {
  threadId, input: input(text), clientUserMessageId: "private-message",
} });
const turn = { id: turnId, items: [], status: "inProgress" };
const started = { method: "turn/started", params: { threadId, turn } };
const reply = { id: 1, result: { turn } };
const tool = { method: "item/started", params: {
  threadId, turnId, startedAtMs: 1,
  item: { type: "commandExecution", id: "private-tool", command: "private-data" },
} };
const receipt = { method: "item/completed", params: {
  threadId, turnId, completedAtMs: 2,
  item: { type: "agentMessage", id: "private-output", phase: "final_answer", text: challenge },
} };

test("a late link preserves order and replays never count twice", () => {
  const trace = codexTrace(threadId, challenge);
  trace.sent(start(challenge + "\n" + challenge));
  for (const event of [started, tool, tool, receipt, receipt, reply]) trace.received(event);
  const report = trace.stop();
  assert.deepEqual(report.delivery, {
    requests: 1, extraCopies: 1, commandItemStarts: 1, acknowledgments: 1, replays: 2, refusals: 0,
  });
  assert.deepEqual(report.order, [
    "turn/start", "turn/started", "commandItemStarted", "itemReplay",
    "challengeAcknowledged", "itemReplay", "TurnStartResponse",
  ]);
  assert.doesNotMatch(JSON.stringify(report), /private/);
});

test("old, foreign, partial and snapshot items cannot supply a new receipt", () => {
  const trace = codexTrace(threadId, challenge);
  trace.received(started);
  trace.received(tool);
  trace.sent(start(challenge));
  trace.received(reply);
  trace.received(tool);
  trace.received({ ...receipt, params: { ...receipt.params, threadId: "other" } });
  for (const patch of [{ phase: "commentary" }, { text: challenge + "!" }]) {
    trace.received({ ...receipt, params: {
      ...receipt.params, item: { ...receipt.params.item, ...patch },
    } });
  }
  trace.received({ method: "turn/completed", params: {
    threadId, turn: { ...turn, status: "completed", items: [receipt.params.item] },
  } });
  trace.received(receipt);
  const report = trace.stop();
  assert.equal(report.delivery.acknowledgments, 0);
  assert.equal(report.delivery.commandItemStarts, 0);
  assert.equal(report.delivery.replays, 1);
});

test("an unrelated echo or prompt cannot establish delivery or refusal", () => {
  const trace = codexTrace(threadId, challenge);
  trace.sent(start(challenge));
  trace.received(started);
  trace.received({ method: "item/started", params: {
    threadId, turnId, startedAtMs: 0, item: {
      type: "userMessage", id: "private-item", clientId: "private-message", content: input("other"),
    },
  } });
  trace.received(tool);
  trace.received(receipt);
  trace.received({ id: 7, method: "item/commandExecution/requestApproval", params: {
    threadId, turnId, itemId: "private-item", startedAtMs: 3,
  } });
  trace.sent({ id: 8, result: { decision: "decline" } });
  const report = trace.stop();
  assert.equal(report.acceptedTurns, 0);
  assert.equal(report.unmappedTurns, 1);
  assert.deepEqual(report.delivery, {
    requests: 1, extraCopies: 0, commandItemStarts: 0, acknowledgments: 0, replays: 0, refusals: 0,
  });
});

test("a refusal needs its own live approval request and can only be observed once", () => {
  const trace = codexTrace(threadId, challenge);
  trace.sent(start(challenge));
  trace.received(started);
  trace.received(reply);
  for (const id of [1, 2, 3]) {
    trace.received({ id, method: "item/commandExecution/requestApproval", params: {
      threadId, turnId, itemId: "private-" + id, startedAtMs: 1,
    } });
  }
  for (const id of [7, 1, 1]) trace.sent({ id, result: { decision: "decline" } });
  trace.received({ method: "turn/completed", params: {
    threadId, turn: { ...turn, status: "failed" },
  } });
  trace.sent({ id: 2, result: { decision: "decline" } });
  const report = trace.stop();
  assert.equal(report.delivery.refusals, 1);
  assert.equal(report.delivery.acknowledgments, 0);
  assert.equal(report.delivery.commandItemStarts, 0);
});

test("malformed and oversized challenge frames fail closed", () => {
  assert.throws(() => codexTrace(threadId, ""), /Invalid Codex trace frame/);
  for (const parts of [input("x".repeat(4097)), input(null), Array(129).fill({})]) {
    const trace = codexTrace(threadId, challenge);
    const frame = start(challenge);
    frame.params.input = parts;
    assert.throws(() => trace.sent(frame), { message: "Invalid Codex trace frame" });
    assert.throws(() => trace.stop(), /closed/);
  }
});

test("the scripted endpoint never acknowledges absent, stale or partial values", async () => {
  const script = ["challenge", "challenge", "receipt"];
  const counts = await withCodexFixture(script, async ({ baseUrl }) => {
    async function send(input, expectedStatus) {
      const response = await new Promise((resolve, reject) => {
        const req = request(baseUrl + "/responses", {
          method: "POST", agent: false, signal: AbortSignal.timeout(3000),
        }, resolve);
        req.on("error", reject);
        const body = JSON.stringify({ input });
        req.write(body.slice(0, 9));
        req.end(body.slice(9));
      });
      assert.equal(response.statusCode, expectedStatus);
      let body = "";
      for await (const chunk of response) body += chunk;
      if (expectedStatus === 400) {
        assert.equal(body, "");
        return;
      }
      return JSON.parse(body.split("\n\n", 1)[0].slice(6)).item.content[0].text;
    }

    const old = await send([], 200);
    const current = await send([], 200);
    await send("", 400);
    await send(old, 400);
    await send(current.slice(0, -1), 400);
    await send(current + "!", 400);
    assert.ok(await send(current, 200) === current);
  });
  assert.deepEqual(counts, { served: 3, remaining: 0 });
});
