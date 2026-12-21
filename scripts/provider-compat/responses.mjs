import { randomUUID } from "node:crypto";
import { codexTrace } from "./codex.mjs";

const data = (frame) => `data: ${JSON.stringify(frame)}\n\n`;

export function responseStream(index, text = "answer") {
  const item = {
    type: "response.output_item.done",
    output_index: 0,
    item: {
      type: "message",
      id: "msg_" + index,
      role: "assistant",
      phase: "final_answer",
      content: [{ type: "output_text", text }],
    },
  };
  const done = { type: "response.completed", response: { id: "resp_" + index } };
  return data(item) + data(done);
}

function matchesRequest(headers, chunks, marker) {
  try {
    if ("authorization" in headers || "cookie" in headers || "content-encoding" in headers ||
        !/^application\/json(?:\s*;|$)/i.test(headers["content-type"])) return false;
    const json = new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks));
    const body = JSON.parse(json);
    const last = Array.isArray(body.input) && body.input.at(-1);
    return body.model === "terax-fixture" && body.stream === true && body.store === false &&
      body.tool_choice === "auto" && typeof body.parallel_tool_calls === "boolean" &&
      body.reasoning && typeof body.reasoning === "object" && !Array.isArray(body.reasoning) &&
      Array.isArray(body.include) && body.include.includes("reasoning.encrypted_content") &&
      last?.type === "message" && last.role === "user" && Array.isArray(last.content) &&
      last.content.length === 1 && last.content[0]?.type === "input_text" &&
      last.content[0].text === marker && !body.input.slice(0, -1).some((entry) =>
        Array.isArray(entry?.content) && entry.content.some((part) =>
          typeof part?.text === "string" && part.text.includes(marker)));
  } catch {
    return false;
  } finally {
    chunks.length = 0;
  }
}

function streamAnswer(res, index, step) {
  const { answer } = step;
  const id = "msg_" + index;
  res.writeHead(200, { "Content-Type": "text/event-stream" });
  res.write(data({ type: "response.created", response: { id: "resp_" + index } }));
  if (!answer) return;
  const item = {
    type: "message", id, role: "assistant", phase: "final_answer",
    content: [],
  };
  res.write(data({ type: "response.output_item.added", output_index: 0, item }));
  res.write(data({
    type: "response.output_text.delta", item_id: id, output_index: 0, content_index: 0, delta: answer,
  }));
  setImmediate(() => {
    if (res.destroyed) return;
    res.once("finish", () => { step.flushed = true; });
    res.end(responseStream(index, answer));
  });
}

// A single-thread scripted exchange. The peer learns each answer only from SSE.
export function responseScript(steps) {
  let current, observer;
  let next = 0;
  let invalid = false;
  const items = new Map();
  let acknowledgments = 0;

  function check(valid) {
    if (!valid || invalid) {
      invalid = true;
      throw new Error("Unexpected Responses exchange");
    }
  }

  function serve(index, headers, chunks, res) {
    if (invalid || current?.index !== index || current.served ||
        !matchesRequest(headers, chunks, current.marker)) return false;
    current.served = true;
    if (steps[index] === "stream") current.answer = randomUUID();
    streamAnswer(res, index + 1, current);
    return true;
  }

  function trace(threadId) {
    check(!observer);
    observer = codexTrace(threadId);

    function start(id, clientUserMessageId) {
      check(next < steps.length && (!current || (current.completed && current.replied &&
        (current.interrupt === undefined || current.interrupted))));
      current = { index: next++, id, clientUserMessageId, marker: randomUUID() };
      const request = { id, method: "turn/start", params: {
        threadId, clientUserMessageId, input: [{ type: "text", text: current.marker, text_elements: [] }],
      } };
      observer.sent(request);
      return request;
    }

    function interrupt(id) {
      check(current?.turn && current.served && !current.answer && current.interrupt === undefined);
      const request = { id, method: "turn/interrupt", params: { threadId, turnId: current.turn } };
      observer.sent(request);
      current.interrupt = id;
      return request;
    }

    function checkItem(turnId, item, method) {
      check(typeof item?.id === "string" && item.id.length > 0 && item.id.length <= 128 &&
        typeof item.type === "string" && item.type.length > 0 && item.type.length <= 128);
      const { id, type } = item;
      const state = items.get(id) ?? { turnId, type };
      check(state.turnId === turnId && state.type === type &&
        !(state.completed && method === "item/started"));
      if (method === "item/completed") state.completed = true;
      items.set(id, state);
    }

    function checkTurn(turn, status) {
      check(turn.status === status && turn.error == null && turn.items.length <= 128);
      for (const item of turn.items) checkItem(turn.id, item);
    }

    function received(frame) {
      const { id, method, params, result } = frame;
      check(current && !frame.error && !(method !== undefined && id !== undefined));
      observer.received(frame);
      if (method === undefined) {
        if (id === current.id) {
          check(!current.replied && (!current.turn || current.turn === result.turn.id));
          checkTurn(result.turn, "inProgress");
          current.replied = result.turn.id;
        } else {
          check(id === current.interrupt && !current.interrupted);
          current.interrupted = true;
        }
        return;
      }
      if (method === "turn/started") {
        check(params.threadId === threadId && !current.completed &&
          (!current.replied || current.replied === params.turn.id) &&
          (!current.turn || current.turn === params.turn.id));
        checkTurn(params.turn, "inProgress");
        current.turn = params.turn.id;
      } else if (method === "item/started" || method === "item/completed") {
        const { item } = params;
        check(params.threadId === threadId && current.turn && params.turnId === current.turn &&
          !current.completed && item.type !== "commandExecution");
        checkItem(current.turn, item, method);
        if (item.type === "userMessage") {
          check((item.clientId == null || item.clientId === current.clientUserMessageId) &&
            item.content.length === 1 && item.content[0]?.type === "text" &&
            item.content[0].text === current.marker);
        } else if (method === "item/completed" && item.type === "agentMessage") {
          check(item.phase === "final_answer" && current.flushed && item.text === current.answer &&
            !current.acknowledged);
          acknowledgments++;
          current.acknowledged = true;
        }
      } else if (method === "turn/completed") {
        check(params.threadId === threadId && current.turn === params.turn.id && current.served &&
          (current.answer ? current.acknowledged : current.interrupt !== undefined));
        checkTurn(params.turn, current.answer ? "completed" : "interrupted");
        current.completed = true;
      }
    }

    function stop() {
      const report = observer.stop();
      check(next === steps.length && current.completed && current.replied &&
        report.startRequests === next && report.acceptedTurns === next &&
        report.acceptedOutcomes.length === next && report.outcomes.length === next &&
        !report.missingStartReplies && !report.unmatchedReplies && !report.unmappedTurns &&
        !report.linkedEarlierTurns && !report.mappedWithoutStart && !report.unfinishedTurns &&
        !report.completionsWithoutStart &&
        report.order.filter((e) => e === "TurnInterruptResponse").length === next - acknowledgments);
      return { ...report, acknowledgments };
    }

    return { start, interrupt, received, stop };
  }
  return { serve, trace };
}
