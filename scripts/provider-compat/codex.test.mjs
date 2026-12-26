import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { request } from "node:http";
import { join } from "node:path";
import test from "node:test";
import { codexTrace } from "./codex.mjs";
import { withCodexFixture } from "./fixture.mjs";
import { responseStream } from "./responses.mjs";

const threadId = "synthetic-thread";
const input = [{ type: "text", text: "private synthetic input" }];
const start = (id, clientUserMessageId = "repeat") => ({
  id, method: "turn/start", params: { threadId, input, clientUserMessageId },
});
const turn = (id, status = "inProgress") => ({ id, status, items: [] });
const started = (id) => ({ method: "turn/started", params: { threadId, turn: turn(id) } });
const ended = (id, status) => ({
  method: "turn/completed", params: { threadId, turn: turn(id, status) },
});
const reply = (id, turnId) => ({ id, result: { turn: turn(turnId) } });

function retryAfterMissingReply() {
  const trace = codexTrace(threadId);
  trace.sent(start(1));
  trace.received(started("first"));
  trace.received({
    method: "item/started",
    params: {
      threadId, turnId: "first", startedAtMs: 1,
      item: { type: "userMessage", id: "item", clientId: "repeat", content: input },
    },
  });
  trace.received(ended("first", "completed"));
  trace.sent(start(2));
  return trace;
}

test("a missing reply and a repeated message ID can accompany two distinct starts", () => {
  const trace = retryAfterMissingReply();
  trace.received(reply(2, "second"));
  trace.received(started("second"));
  trace.received({
    id: 3, method: "item/commandExecution/requestApproval",
    params: { threadId, turnId: "second", itemId: "command", startedAtMs: 2 },
  });
  trace.sent({ id: 3, method: "turn/interrupt", params: { threadId, turnId: "second" } });
  trace.received({ id: 3, result: {} });
  trace.received(ended("second", "interrupted"));
  assert.deepEqual(trace.stop(), {
    startRequests: 2, repeatedClientIds: 1, missingStartReplies: 1, unmatchedReplies: 0,
    acceptedTurns: 2, linkedEarlierTurns: 0, duplicateStarts: 0, unmappedTurns: 0, mappedWithoutStart: 0,
    unfinishedTurns: 0, completionsWithoutStart: 0,
    outcomes: ["completed", "interrupted"],
    acceptedOutcomes: ["completed", "interrupted"],
    order: [
      "turn/start", "turn/started", "item/started", "turn/completed",
      "turn/start", "TurnStartResponse", "turn/started",
      "item/commandExecution/requestApproval", "turn/interrupt",
      "TurnInterruptResponse", "turn/completed",
    ],
  });
});

test("steering an existing turn cannot count it as a new acceptance on retry", () => {
  for (const link of ["message", "response"]) {
    const trace = codexTrace(threadId);
    trace.received(started("existing"));
    trace.sent(start(1));
    if (link === "response") {
      trace.received(reply(1, "existing"));
    } else {
      trace.received({ method: "item/started", params: {
        threadId, turnId: "existing", startedAtMs: 1,
        item: { type: "userMessage", id: "item", clientId: "repeat", content: input },
      } });
    }
    trace.received(ended("existing", "completed"));
    trace.sent(start(2));
    trace.received(started("new"));
    trace.received(reply(2, "new"));
    trace.received(ended("new", "completed"));
    const report = trace.stop();
    assert.equal(report.acceptedTurns, 1);
    assert.equal(report.linkedEarlierTurns, 1);
    assert.equal(report.unmappedTurns, 0);
    assert.equal(report.mappedWithoutStart, 0);
  }
});

test("a retry steering another active turn does not backdate the message echo", () => {
  const trace = codexTrace(threadId);
  trace.sent(start(1));
  trace.received(started("first"));
  trace.received(reply(1, "first"));
  trace.received(ended("first", "completed"));
  trace.received(started("other"));
  trace.sent(start(2));
  trace.received(reply(2, "other"));
  trace.received({ method: "item/started", params: {
    threadId, turnId: "other", startedAtMs: 1,
    item: { type: "userMessage", id: "retry", clientId: "repeat", content: input },
  } });
  trace.received(ended("other", "failed"));
  const report = trace.stop();
  assert.equal(report.acceptedTurns, 1);
  assert.equal(report.linkedEarlierTurns, 1);
  assert.deepEqual(report.acceptedOutcomes, ["completed"]);
});

test("only linked new turns contribute to the accepted outcomes", () => {
  for (const id of ["one", "two"]) {
    const trace = codexTrace(threadId);
    trace.sent(start(1));
    trace.received(reply(1, id));
    trace.received(started("one"));
    trace.received(ended("one", "failed"));
    trace.received(started("two"));
    trace.received(ended("two", "completed"));
    const report = trace.stop();
    assert.deepEqual(report.outcomes, ["failed", "completed"]);
    assert.deepEqual(report.acceptedOutcomes, [id === "one" ? "failed" : "completed"]);
  }
});

test("the same retry with a replayed notification counts one accepted turn", () => {
  const trace = retryAfterMissingReply();
  trace.received(started("first"));
  trace.received(reply(2, "first"));
  const report = trace.stop();
  assert.equal(report.repeatedClientIds, 1);
  assert.equal(report.duplicateStarts, 1);
  assert.equal(report.acceptedTurns, 1);
  assert.equal(report.missingStartReplies, 1);
});

test("a user message in the completed turn can supply a missing link", () => {
  const trace = codexTrace(threadId);
  trace.sent(start(1));
  trace.received(started("first"));
  const completion = ended("first", "completed");
  completion.params.turn.items.push({
    type: "userMessage", id: "item", clientId: "repeat", content: input,
  });
  trace.received(completion);
  const report = trace.stop();
  assert.equal(report.acceptedTurns, 1);
  assert.equal(report.missingStartReplies, 1);
});

test("an interrupt request and a process stop do not imply an interrupted turn", () => {
  const trace = codexTrace(threadId);
  trace.sent(start(1));
  trace.received(started("first"));
  trace.sent({ id: 2, method: "turn/interrupt", params: { threadId, turnId: "first" } });
  const stopped = trace.stop();
  assert.equal(stopped.unfinishedTurns, 1);
  assert.deepEqual(stopped.outcomes, []);
  assert.deepEqual(stopped.acceptedOutcomes, []);
  assert.throws(() => trace.received(reply(1, "first")), /closed/);

  const restarted = codexTrace(threadId);
  restarted.received(reply(1, "first"));
  restarted.sent(start(1));
  restarted.received(started("first"));
  restarted.received(reply(1, "first"));
  restarted.received(ended("first", "failed"));
  const report = restarted.stop();
  assert.equal(report.unmatchedReplies, 1);
  assert.equal(report.repeatedClientIds, 0);
  assert.equal(report.duplicateStarts, 0);
  assert.deepEqual(report.outcomes, ["failed"]);
});

test("unrelated and partial observations never establish acceptance", () => {
  const trace = codexTrace(threadId);
  trace.sent({ id: 0, method: "thread/read", params: { threadId } });
  trace.sent(start(1));
  trace.sent(start("1", "different"));
  trace.received({ id: 1, error: { code: -1, message: "private synthetic error" } });
  trace.received(reply("1", "reply-only"));
  const unrelated = started("unmapped");
  unrelated.params.turn.clientTurnId = "repeat";
  trace.received(unrelated);
  trace.received({ method: "item/completed", params: {
    threadId, turnId: "unmapped", completedAtMs: 1,
    item: { type: "userMessage", id: "item", clientId: "other", content: input },
  } });
  trace.received({ method: "turn/started", params: { threadId: "other", turn: turn("reply-only") } });
  trace.received(ended("end-only", "completed"));
  trace.received({ method: "private synthetic method" });
  const report = trace.stop();
  assert.equal(report.acceptedTurns, 0);
  assert.equal(report.missingStartReplies, 0);
  assert.equal(report.unmappedTurns, 1);
  assert.equal(report.mappedWithoutStart, 1);
  assert.equal(report.completionsWithoutStart, 1);
  assert.deepEqual(report.order, [
    "turn/start", "turn/start", "JSONRPCError", "TurnStartResponse",
    "turn/started", "item/completed", "turn/completed",
  ]);
  assert.doesNotMatch(JSON.stringify(report), /private|synthetic|repeat"|reply-only|end-only/);
});

test("absent client IDs and assistant text cannot link a start", () => {
  const trace = codexTrace(threadId);
  trace.sent(start(1, null));
  trace.sent(start(2, null));
  const notice = started("first");
  notice.params.turn.items = [
    { type: "userMessage", id: "input", clientId: null, content: input },
  ];
  trace.received(notice);
  trace.received({
    method: "item/started",
    params: {
      threadId, turnId: "first", startedAtMs: 1,
      item: { type: "agentMessage", id: "output", text: "turn/completed" },
    },
  });
  const report = trace.stop();
  assert.equal(report.repeatedClientIds, 0);
  assert.equal(report.acceptedTurns, 0);
  assert.deepEqual(report.order, ["turn/start", "turn/start", "turn/started"]);
});

test("malformed, ambiguous and over-budget input fails without echoing payloads", () => {
  for (const invalid of [
    null, { method: "turn/started" }, ended("a", "private"),
    { method: "turn/started", params: { threadId: null, turn: turn("a") } },
    { id: 1, result: { turn: { id: "a" } } },
    { ...reply(1, "a"), error: { code: 1, message: "private" } },
    started("x".repeat(129)),
  ]) {
    const trace = codexTrace(threadId);
    trace.sent(start(1));
    assert.throws(() => trace.received(invalid), { message: "Invalid Codex trace frame" });
    assert.throws(() => trace.stop(), /closed/);
  }
  const reused = codexTrace(threadId);
  reused.sent(start(1));
  reused.received(reply(1, "a"));
  assert.throws(() => reused.sent(start(1)), /Invalid/);
  const trace = codexTrace(threadId);
  for (let i = 0; i < 128; i++) trace.received(started("a"));
  assert.throws(() => trace.received(started("b")), /full/);
  assert.throws(() => trace.stop(), /closed/);
});

test("the fixed Responses SSE body contains only text and a terminal frame", () => {
  const body = responseStream(1);
  assert.ok(Buffer.byteLength(body) < 512);
  const records = body.split("\n\n");
  assert.equal(records.pop(), "");
  const frames = records.map((record) => {
    assert.ok(record.startsWith("data: "));
    return JSON.parse(record.slice(6));
  });
  assert.deepEqual(frames.map((frame) => frame.type), [
    "response.output_item.done", "response.completed",
  ]);
  assert.equal(frames[0].item.role, "assistant");
  assert.equal(frames[0].item.type, "message");
  assert.deepEqual(frames[0].item.content, [{ type: "output_text", text: "answer" }]);
});

function post(base, route = "/responses") {
  return new Promise((resolve, reject) => {
    const req = request(base + route, {
      method: "POST", agent: false, signal: AbortSignal.timeout(3000),
    }, resolve);
    req.on("error", reject);
    req.end('{"input":"synthetic"}');
  });
}

async function expectText(base, index) {
  const reply = await post(base);
  assert.equal(reply.statusCode, 200);
  assert.equal(reply.headers["content-type"], "text/event-stream");
  let body = "";
  for await (const chunk of reply) body += chunk;
  assert.equal(body, responseStream(index));
}

test("the private fixture serves a finite script and cleans up interrupted streams", async () => {
  let project, profile;
  const result = await withCodexFixture(["complete", "fail", "hold", "complete"],
    async ({ cwd, env, baseUrl }) => {
      project = cwd;
      profile = env.CODEX_HOME;
      assert.equal(new URL(baseUrl).hostname, "127.0.0.1");
      assert.ok(profile === join(env.USERPROFILE, ".codex"));
      assert.ok(existsSync(project) && existsSync(profile));
      assert.deepEqual(Object.keys(env).filter((key) => key !== "SystemRoot").sort(),
        ["APPDATA", "CODEX_HOME", "HOME", "LOCALAPPDATA", "TEMP", "TMP", "USERPROFILE"]);
      assert.equal((await post(baseUrl, "/other")).statusCode, 404);
      await expectText(baseUrl, 1);
      assert.equal((await post(baseUrl)).statusCode, 400);
      const held = await post(baseUrl);
      assert.equal(held.complete, false);
      held.destroy();
      await expectText(baseUrl, 4);
      assert.equal((await post(baseUrl)).statusCode, 400);
    });
  assert.deepEqual(result, { served: 4, remaining: 0 });
  assert.ok(!existsSync(project) && !existsSync(profile));
});

test("a failed fixture closes a held request and drops its profile", async () => {
  let profile, closed;
  await assert.rejects(withCodexFixture(["hold"], async ({ env, baseUrl }) => {
    profile = env.CODEX_HOME;
    const stream = await post(baseUrl);
    closed = new Promise((resolve) => stream.once("close", resolve));
    throw new Error("synthetic stop");
  }), /synthetic stop/);
  await closed;
  assert.ok(!existsSync(profile));
  await assert.rejects(withCodexFixture(["invalid"], () => assert.fail()), /Invalid response/);
});
