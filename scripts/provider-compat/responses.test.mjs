import assert from "node:assert/strict";
import { EventEmitter, once } from "node:events";
import { existsSync } from "node:fs";
import { request } from "node:http";
import test from "node:test";
import { withCodexFixture } from "./fixture.mjs";
import { responseScript } from "./responses.mjs";

const message = (role, text) => ({ type: "message", role, content: [{ type: "input_text", text }] });
const user = (text) => message("user", text);
const body = (text, history = []) => ({
  model: "terax-fixture", stream: true,
  input: [message("developer", "Synthetic text only."), ...history, user(text)],
  tool_choice: "auto", parallel_tool_calls: false, reasoning: { effort: "medium" },
  store: false, include: ["reasoning.encrypted_content"],
});

function post(baseUrl, payload, headers = {}) {
  return new Promise((resolve, reject) => {
    const req = request(baseUrl + "/responses", {
      method: "POST", agent: false, signal: AbortSignal.timeout(3000),
      headers: { "Content-Type": "application/json", ...headers },
    }, resolve);
    req.on("error", reject);
    const bytes = typeof payload === "string" ? payload : JSON.stringify(payload);
    req.write(bytes.slice(0, 7));
    req.end(bytes.slice(7));
  });
}

async function answer(url, payload, index) {
  const res = await post(url, payload);
  assert.equal(res.statusCode, 200);
  assert.equal(res.headers["content-type"], "text/event-stream");
  let text = "";
  for await (const chunk of res) text += chunk;
  const records = text.split("\n\n");
  assert.equal(records.pop(), "");
  const events = records.map((line) => JSON.parse(line.slice(6)));
  assert.deepEqual(events.map((e) => e.type), [
    "response.created", "response.output_item.added", "response.output_text.delta",
    "response.output_item.done", "response.completed",
  ]);
  const [created, added, delta, done, completed] = events;
  assert.equal(created.response.id, "resp_" + index);
  assert.equal(completed.response.id, created.response.id);
  assert.equal(added.item.id, done.item.id);
  assert.equal(delta.item_id, done.item.id);
  assert.ok(delta.delta === done.item.content[0].text && !JSON.stringify(payload).includes(delta.delta));
  return done.item;
}

const threadId = "fixture-thread";
const event = (method, params) => ({ method, params: { threadId, ...params } });
const turn = (id, status = "inProgress") => ({
  id: "turn-" + id, clientTurnId: null, rootTurnId: null, items: [], itemsView: "full",
  status, error: null, startedAt: null, completedAt: null, durationMs: null,
});
const end = (id, status = "completed") => event("turn/completed", { turn: turn(id, status) });
const receipt = (id, itemId, text) => event("item/completed", {
  turnId: turn(id).id, completedAtMs: 2, item: {
    type: "agentMessage", id: itemId, text, phase: "final_answer",
    moderation: null, memoryCitation: null, delivery: null, questions: null,
  },
});

function start(trace, id, lateReply = false) {
  const { params } = trace.start(id, "same");
  if (!lateReply) trace.received({ id, result: { turn: turn(id) } });
  trace.received(event("turn/started", { turn: turn(id) }));
  trace.received(event("item/started", {
    turnId: turn(id).id, startedAtMs: 1,
    item: { type: "userMessage", id: "user-" + id, clientId: "same", content: params.input },
  }));
  return params.input[0].text;
}

for (const mode of ["truncated", "pending"]) {
  test(`a delta cannot earn a receipt while the final SSE write is ${mode}`, async () => {
    const script = responseScript(["stream"]);
    const trace = script.trace(threadId);
    const chunks = [Buffer.from(JSON.stringify(body(start(trace, 1))))];
    const res = new EventEmitter();
    let data = "";
    res.writeHead = () => {};
    res.write = (chunk) => { data += chunk; };
    res.end = res.write;
    assert.ok(script.serve(0, { "content-type": "application/json" }, chunks, res));
    res.destroyed = mode === "truncated";
    await new Promise(setImmediate);
    const events = data.trim().split("\n\n").map((line) => JSON.parse(line.slice(6)));
    assert.equal(events.length, mode === "truncated" ? 3 : 5);
    const delta = events[2];
    assert.equal(delta.type, "response.output_text.delta");
    assert.ok(delta.delta);
    assert.throws(() => trace.received(receipt(1, delta.item_id, delta.delta)),
      { message: "Unexpected Responses exchange" });
  });
}

const agentStart = (id, itemId) => event("item/started", {
  turnId: turn(id).id, startedAtMs: 2, item: { type: "agentMessage", id: itemId, text: "" },
});

for (const mode of [
  "ok", "failed reply", "user ID", "snapshot ID", "missing receipt", "late item start",
  "failed completion", "completion error",
]) {
  test(`one streamed turn with a late start reply: ${mode}`, async () => {
    const run = withCodexFixture(["stream"], async ({ baseUrl, responseTrace }) => {
      const trace = responseTrace(threadId);
      const marker = start(trace, 1, true);
      const output = await answer(baseUrl, body(marker), 1);
      const id = mode === "user ID" ? "user-1" : output.id;
      if (mode === "ok") trace.received(agentStart(1, id));
      if (mode !== "missing receipt") trace.received(receipt(1, id, output.content[0].text));
      if (mode === "late item start") trace.received(agentStart(1, id));
      const completion = end(1, mode === "failed completion" ? "failed" : "completed");
      if (mode === "completion error") completion.params.turn.error = { message: "failed" };
      trace.received(completion);
      const reply = turn(1, mode === "failed reply" ? "failed" : "inProgress");
      if (mode === "snapshot ID") reply.items.push({ type: "userMessage", id, content: [] });
      trace.received({ id: 1, result: { turn: reply } });
      const report = trace.stop();
      assert.equal(report.acceptedTurns, 1);
      assert.equal(report.acknowledgments, 1);
      assert.deepEqual(report.acceptedOutcomes, ["completed"]);
    });
    if (mode === "ok") assert.deepEqual(await run, { served: 1, remaining: 0 });
    else await assert.rejects(run, { message: "Unexpected Responses exchange" });
  });
}

test("a retry reuses the client ID but requires a fresh challenge and SSE answer", async () => {
  const counts = await withCodexFixture(["stream", "stream"], async ({ baseUrl, responseTrace }) => {
    const trace = responseTrace(threadId);
    const history = [];
    for (const id of [1, 2]) {
      const marker = start(trace, id);
      if (id === 2) {
        trace.received(event("turn/started", { turn: turn(id) }));
        const stale = await post(baseUrl, body(history[0].content[0].text));
        assert.equal(stale.statusCode, 400);
        stale.resume();
      }
      const item = await answer(baseUrl, body(marker, history), id);
      trace.received(receipt(id, item.id, item.content[0].text));
      trace.received(end(id));
      history.push(user(marker), item);
    }
    const report = trace.stop();
    assert.equal(report.repeatedClientIds, 1);
    assert.equal(report.duplicateStarts, 1);
    assert.equal(report.acceptedTurns, 2);
    assert.deepEqual(report.acceptedOutcomes, ["completed", "completed"]);
    assert.equal(report.acknowledgments, 2);
    assert.ok(history.every((item) => !JSON.stringify(report).includes(item.content[0].text)));
  });
  assert.deepEqual(counts, { served: 2, remaining: 0 });
});

test("copied prompts, stale answers, reused items and wrong turns fail the verdict", async () => {
  for (const bad of [
    "copy", "old answer", "old item", "old turn", "duplicate", "extra outcome", "old echo", "racing start",
  ]) {
    await assert.rejects(withCodexFixture(["stream", "stream"], async ({ baseUrl, responseTrace }) => {
      const trace = responseTrace(threadId);
      const old = await answer(baseUrl, body(start(trace, 1)), 1);
      trace.received(receipt(1, old.id, old.content[0].text));
      trace.received(end(1));
      const marker = start(trace, 2);
      if (bad === "racing start") trace.received(agentStart(1, old.id));
      if (bad === "old echo") trace.received(event("item/completed", {
        turnId: turn(2).id, completedAtMs: 2, item: {
          type: "userMessage", id: "user-2", clientId: "same",
          content: [{ type: "text", text: "previous", text_elements: [] }],
        },
      }));
      const item = await answer(baseUrl, body(marker), 2);
      const text = bad === "copy" ? marker : bad === "old answer" ? old.content[0].text : item.content[0].text;
      const frame = receipt(bad === "old turn" ? 1 : 2, bad === "old item" ? old.id : item.id, text);
      trace.received(frame);
      if (bad === "duplicate") trace.received(frame);
      trace.received(end(2));
      if (bad === "extra outcome") trace.received(end(3, "failed"));
      trace.stop();
    }), { message: "Unexpected Responses exchange" }, bad);
  }
});

test("interrupt after response.created closes a partial stream without a receipt", async () => {
  let profile;
  const counts = await withCodexFixture(["stall"], async ({ baseUrl, responseTrace, env }) => {
    profile = env.CODEX_HOME;
    const trace = responseTrace(threadId);
    const res = await post(baseUrl, body(start(trace, 1)));
    let partial = "";
    res.setEncoding("utf8");
    for await (const chunk of res.iterator({ destroyOnReturn: false })) {
      partial += chunk;
      if (partial.includes("\n\n")) break;
    }
    assert.equal(JSON.parse(partial.slice(6)).type, "response.created");
    assert.equal(res.complete, false);
    const interrupt = trace.interrupt(2);
    assert.equal(interrupt.params.turnId, turn(1).id);
    const closed = once(res, "close");
    res.destroy();
    await closed;
    trace.received({ id: 2, result: {} });
    trace.received(end(1, "interrupted"));
    const report = trace.stop();
    assert.deepEqual(report.acceptedOutcomes, ["interrupted"]);
    assert.equal(report.acknowledgments, 0);
    assert.equal(report.unfinishedTurns, 0);
  });
  assert.deepEqual(counts, { served: 1, remaining: 0 });
  assert.ok(!existsSync(profile));
});

test("a completed interrupt needs its reply before the next start", async () => {
  for (const waitForReply of [false, true]) {
    const run = withCodexFixture(["stall", "stream"], async ({ baseUrl, responseTrace }) => {
      const trace = responseTrace(threadId);
      const res = await post(baseUrl, body(start(trace, 1)));
      trace.interrupt(2);
      res.destroy();
      trace.received(end(1, "interrupted"));
      if (!waitForReply) {
        assert.throws(() => trace.start(3, "same"), { message: "Unexpected Responses exchange" });
        return;
      }
      trace.received({ id: 2, result: {} });
      const output = await answer(baseUrl, body(start(trace, 3)), 2);
      trace.received(receipt(3, output.id, output.content[0].text));
      trace.received(end(3));
      const report = trace.stop();
      assert.deepEqual(report.acceptedOutcomes, ["interrupted", "completed"]);
      assert.equal(report.acknowledgments, 1);
    });
    assert.equal((await run).served, waitForReply ? 2 : 1);
  }
});

test("invalid envelopes and stale history cannot consume steps or elicit a receipt", async () => {
  const counts = await withCodexFixture(["stream"], async ({ baseUrl, responseTrace }) => {
    const marker = start(responseTrace(threadId), 1);
    const valid = body(marker);
    for (const [payload, headers] of [
      ["{private"], [{ input: marker }], [{ ...valid, stream: false }], [{ ...valid, store: true }],
      [{ ...valid, model: "other" }], [body("private", [user(marker)])], [body(marker, [user(marker)])],
      [body(marker + "!")], [{ ...valid, include: [] }], [{ ...valid, reasoning: null }],
      [{ ...valid, input: [message("assistant", marker)] }],
      [valid, { Authorization: "private" }], [valid, { "Content-Type": "text/plain" }],
    ]) {
      const res = await post(baseUrl, payload, headers);
      assert.equal(res.statusCode, 400);
      for await (const _ of res) assert.fail("Unexpected response body");
    }
  });
  assert.deepEqual(counts, { served: 0, remaining: 1 });
});
