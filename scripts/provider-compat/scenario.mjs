// Opt-in in-process transport and shared loopback fixture client.
import { randomUUID } from "node:crypto";
import { request } from "node:http";
import { PassThrough, Readable } from "node:stream";
import { finished } from "node:stream/promises";
import { codexTrace } from "./codex.mjs";
import { isMain, withCodexFixture } from "./fixture.mjs";
import { responseStream } from "./responses.mjs";

const threadId = "fixture-thread";
const turn = (id, status = "inProgress") => ({ id, status, items: [] });
const notice = (method, params) => ({ method, params: { threadId, ...params } });
const started = (id) => notice("turn/started", { turn: turn(id) });
const ended = (id, status) => notice("turn/completed", { turn: turn(id, status) });
const reply = (id, turnId) => ({ id, result: { turn: turn(turnId) } });

export function post(baseUrl, input) {
  if (!/^http:\/\/127\.0\.0\.1:\d{1,5}\/[a-f0-9-]{36}\/v1$/.test(baseUrl)) {
    throw new Error("Expected loopback fixture");
  }
  return new Promise((resolve, reject) => {
    const req = request(baseUrl + "/responses", {
      method: "POST", agent: false, signal: AbortSignal.timeout(3000),
    }, resolve);
    req.on("error", reject);
    req.end(JSON.stringify({ input }));
  });
}

export async function fixtureText(baseUrl, input, index) {
  const response = await post(baseUrl, input);
  let body = "";
  for await (const chunk of response) {
    body += chunk;
    if (body.length > 1024) throw new Error("Oversized fixture response");
  }
  if (response.statusCode !== 200) throw new Error("Fixture delivery refused");
  const first = JSON.parse(body.split("\n\n", 1)[0].slice("data: ".length));
  const text = first.item.content[0].text;
  if (typeof text !== "string" || body !== responseStream(index, text)) {
    throw new Error("Unexpected fixture response");
  }
  return text;
}

// The fake lead only sees the worker value through the delivery frame. A
// successful HTTP exchange alone supplies neither a start nor a receipt.
async function deliver(trace, model, input, { id = 1, busy = false, lost = false } = {}) {
  const turnId = "turn-" + id;
  if (busy) trace.received(started(turnId));
  trace.sent({ id, method: "turn/start", params: {
    threadId, clientUserMessageId: "fixture-message", input,
  } });
  if (!busy) trace.received(started(turnId));
  if (!lost) trace.received(reply(id, turnId));
  trace.received(notice("item/started", {
    turnId, startedAtMs: 1,
    item: { type: "userMessage", id: "message", clientId: "fixture-message", content: input },
  }));
  trace.received(notice("item/started", {
    turnId, startedAtMs: 2, item: { type: "commandExecution", id: "operation" },
  }));
  const receipt = await model(input[0].text);
  trace.received(notice("item/completed", {
    turnId, completedAtMs: 3,
    item: { type: "agentMessage", id: "receipt", phase: "final_answer", text: receipt },
  }));
  trace.received(ended(turnId, "completed"));
}

// Drop a real in-memory frame stream after acceptance and before the reply.
export async function syntheticStreamReset() {
  const challenge = randomUUID();
  const prior = codexTrace(threadId, challenge);
  const input = [{ type: "text", text: challenge }];
  const clientId = "fixture-message";
  const stream = new PassThrough({ objectMode: true });
  stream.on("data", prior.received);
  const closed = finished(stream, { cleanup: true }).catch((error) => error);
  prior.sent({ id: 1, method: "turn/start", params: {
    threadId, input, clientUserMessageId: clientId,
  } });
  stream.write(started("active"));
  stream.write(notice("item/started", {
    turnId: "active", startedAtMs: 1,
    item: { type: "userMessage", id: "message", clientId, content: input },
  }));
  const reset = new Error("Synthetic stream reset");
  stream.destroy(reset);
  if ((await closed) !== reset || !stream.destroyed) throw new Error("Expected stream reset");
  const streamReset = prior.stop();

  const next = codexTrace(threadId, challenge);
  const replay = Readable.from([reply(1, "active"), started("active"), ended("active", "completed")]);
  for await (const frame of replay) next.received(frame);
  return { streamReset, freshStream: next.stop() };
}

export async function syntheticRun() {
  const cases = {};
  const steps = [
    "complete", "challenge", "receipt", "challenge", "receipt",
    "challenge", "receipt", "receipt", "hold", "challenge", "receipt",
  ];
  const http = await withCodexFixture(steps, async ({ baseUrl }) => {
    let index = 0;
    const model = (input) => fixtureText(baseUrl, input, ++index);
    await model([]);
    async function runDelivery(name) {
      const text = { type: "text", text: await model([]) };
      const trace = codexTrace(threadId, text.text);
      const input = name === "idle" ? [text, text] : [text];
      await deliver(trace, model, input, { busy: name === "busy", lost: name === "retry" });
      if (name === "retry") await deliver(trace, model, input, { id: 2 });
      cases[name] = trace.stop();
    }
    await runDelivery("idle");
    await runDelivery("busy");
    await runDelivery("retry");

    function begin() {
      const text = { type: "text", text: randomUUID() };
      const trace = codexTrace(threadId, text.text);
      trace.sent({ id: 1, method: "turn/start", params: { threadId, input: [text] } });
      trace.received(started("active"));
      trace.received(reply(1, "active"));
      return { trace, text };
    }

    const { trace: cancel, text } = begin();
    const held = await post(baseUrl, [text]);
    index++;
    try {
      if (held.statusCode !== 200 || held.complete) throw new Error("Expected held stream");
      cancel.sent({ id: 2, method: "turn/interrupt", params: { threadId, turnId: "active" } });
    } finally {
      held.destroy();
    }
    cancel.received({ id: 2, result: {} });
    cancel.received(ended("active", "interrupted"));
    cases.cancel = cancel.stop();

    const { trace: refused } = begin();
    refused.received({ id: 1, ...notice("item/commandExecution/requestApproval", {
      turnId: "active", itemId: "blocked", startedAtMs: 1,
    }) });
    refused.sent({ id: 1, result: { decision: "decline" } });
    refused.received(ended("active", "failed"));
    cases.refused = refused.stop();

    Object.assign(cases, await syntheticStreamReset());
    await runDelivery("freshTrace");
  });
  return { transport: "synthetic-v1", providerVersion: null, http, cases };
}

if (isMain(import.meta)) {
  if (process.argv.length !== 3 || process.argv[2] !== "--synthetic") {
    process.exitCode = 2;
    console.error("Expected --synthetic");
  } else {
    try {
      console.log(JSON.stringify(await syntheticRun()));
    } catch {
      process.exitCode = 1;
      console.error("Synthetic run failed");
    }
  }
}
