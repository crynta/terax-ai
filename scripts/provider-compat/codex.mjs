const identifier = (value) =>
  typeof value === "string" && value.length > 0 && value.length <= 128;
const requestId = (value) => identifier(value) || Number.isSafeInteger(value);
const terminal = new Set(["completed", "failed", "interrupted"]);

function requireFrame(valid) {
  if (!valid) throw new Error("Invalid Codex trace frame");
}

function checkTurn(turn) {
  requireFrame(
    identifier(turn?.id) && Array.isArray(turn.items) &&
    (turn.status === "inProgress" || terminal.has(turn.status)),
  );
}

// One app-server connection and one thread. Never infer a turn from send order.
export function codexTrace(threadId, challenge) {
  const delivery = challenge === undefined ? null : deliveryEvidence(challenge);
  requireFrame(identifier(threadId));
  const requests = new Map();
  const messages = new Map();
  const mapped = new Map();
  const started = new Map();
  const finished = new Map();
  const order = [];
  let repeatedClientIds = 0;
  let duplicateStarts = 0;
  let unmatchedReplies = 0;
  let frames = 0;
  let closed = false;

  function record(consume) {
    return (frame) => {
      if (closed) throw new Error("Codex trace closed");
      try {
        if (++frames > 128) throw new Error("Codex trace full");
        requireFrame(frame && typeof frame === "object" && !Array.isArray(frame));
        consume(frame);
      } catch (error) {
        closed = true;
        throw error;
      }
    };
  }

  function sent(frame) {
    const { method, params, id } = frame;
    if (method === undefined && delivery) {
      delivery.decision(frame, order, finished);
      return;
    }
    if (method !== "turn/start" && method !== "turn/interrupt") return;
    requireFrame(requestId(id) && !requests.has(id) && params?.threadId === threadId);
    if (method === "turn/start") {
      const clientId = params.clientUserMessageId;
      requireFrame(Array.isArray(params.input) && (clientId == null || identifier(clientId)));
      delivery?.sent(frames, params.input);
      if (clientId != null) {
        if (messages.has(clientId)) repeatedClientIds++;
        messages.set(clientId, frames);
      }
    } else {
      requireFrame(identifier(params.turnId));
    }
    requests.set(id, { method, sentAt: frames });
    order.push(method);
  }

  function link(turnId, sentAt, content) {
    delivery?.link(turnId, sentAt, content);
    mapped.set(turnId, Math.min(sentAt, mapped.get(turnId) ?? sentAt));
  }

  function reply({ id, result, error }) {
    requireFrame(requestId(id) && (result === undefined) !== (error === undefined));
    const request = requests.get(id);
    if (!request) {
      unmatchedReplies++;
      return;
    }
    if (error !== undefined) {
      requireFrame(Number.isSafeInteger(error?.code) && typeof error.message === "string");
      order.push("JSONRPCError");
    } else if (request.method === "turn/start") {
      checkTurn(result?.turn);
      link(result.turn.id, request.sentAt);
      order.push("TurnStartResponse");
    } else {
      requireFrame(result && typeof result === "object" && !Array.isArray(result));
      order.push("TurnInterruptResponse");
    }
    requests.set(id, null);
  }

  function observeItem(turnId, item) {
    requireFrame(identifier(item?.type) && identifier(item.id));
    if (item.type !== "userMessage") return false;
    requireFrame(Array.isArray(item.content) && (item.clientId == null || identifier(item.clientId)));
    if (messages.has(item.clientId)) link(turnId, messages.get(item.clientId), item.content);
    return true;
  }

  function received(frame) {
    const { method, params, id } = frame;
    if (method === undefined) return reply(frame);
    requireFrame(typeof method === "string");
    if (identifier(params?.threadId) && params.threadId !== threadId) return;
    if (method === "turn/started" || method === "turn/completed") {
      requireFrame(id === undefined && params?.threadId === threadId);
      const { turn } = params;
      checkTurn(turn);
      requireFrame(turn.items.length <= 128);
      for (const item of turn.items) observeItem(turn.id, item);
      if (method === "turn/started") {
        requireFrame(turn.status === "inProgress");
        requireFrame(!finished.has(turn.id) || started.has(turn.id));
        if (started.has(turn.id)) duplicateStarts++;
        else started.set(turn.id, frames);
      } else {
        requireFrame(terminal.has(turn.status) && !finished.has(turn.id));
        finished.set(turn.id, turn.status);
      }
    } else if (method === "item/started" || method === "item/completed") {
      requireFrame(id === undefined && params?.threadId === threadId && identifier(params.turnId));
      const time = method === "item/started" ? params.startedAtMs : params.completedAtMs;
      requireFrame(Number.isSafeInteger(time));
      if (!observeItem(params.turnId, params.item)) {
        if (delivery && started.has(params.turnId) && !finished.has(params.turnId)) {
          delivery.item(method, params, frames, order);
        }
        return;
      }
    } else if (method === "item/commandExecution/requestApproval") {
      requireFrame(
        requestId(id) && params?.threadId === threadId && identifier(params.turnId) &&
        identifier(params.itemId) && Number.isSafeInteger(params.startedAtMs),
      );
      if (delivery && started.has(params.turnId) && !finished.has(params.turnId)) {
        delivery.approval(id, params.turnId, frames);
      }
    } else {
      return;
    }
    order.push(method);
  }

  function stop() {
    if (closed) throw new Error("Codex trace closed");
    closed = true;
    const linked = [...started].filter(([id]) => mapped.has(id));
    const accepted = new Set(
      linked.filter(([id, first]) => mapped.get(id) < first).map(([id]) => id),
    );
    const ended = [...finished.keys()].filter((id) => started.has(id)).length;
    return {
      startRequests: order.filter((event) => event === "turn/start").length,
      repeatedClientIds,
      missingStartReplies: [...requests.values()].filter((r) => r?.method === "turn/start").length,
      unmatchedReplies,
      acceptedTurns: accepted.size,
      acceptedOutcomes: [...finished].filter(([id]) => accepted.has(id)).map(([, status]) => status),
      linkedEarlierTurns: linked.length - accepted.size,
      duplicateStarts,
      unmappedTurns: started.size - linked.length,
      mappedWithoutStart: mapped.size - linked.length,
      unfinishedTurns: started.size - ended,
      completionsWithoutStart: finished.size - ended,
      outcomes: [...finished.values()],
      ...(delivery ? { delivery: delivery.summary(order) } : {}),
      order: order.filter(Boolean),
    };
  }

  return { sent: record(sent), received: record(received), stop };
}

// Optional synthetic receipt evidence. A link can arrive after the item, but
// the matching send must precede it. Never replay items from turn snapshots.
function deliveryEvidence(challenge) {
  requireFrame(identifier(challenge) && challenge.length >= 16);
  const sends = new Set();
  const links = new Map();
  const pending = new Map();
  const events = [];
  let extraCopies = 0;

  function count(input) {
    requireFrame(input.length <= 128);
    let copies = 0;
    for (const part of input) {
      if (part?.type !== "text") continue;
      requireFrame(typeof part.text === "string" && part.text.length <= 4096);
      copies += part.text.split(challenge).length - 1;
    }
    return copies;
  }

  function sent(at, input) {
    const copies = count(input);
    if (copies) {
      sends.add(at);
      extraCopies += copies - 1;
    }
  }

  function link(turnId, at, content) {
    if (!sends.has(at) || (content && !count(content))) return;
    links.set(turnId, Math.min(links.get(turnId) ?? at, at));
  }

  function item(method, { turnId, item }, at, order) {
    let kind;
    if (method === "item/started" && item.type === "commandExecution") {
      kind = "commandItemStarted";
    } else if (method === "item/completed" && item.type === "agentMessage" &&
               item.phase === "final_answer" && item.text === challenge) {
      kind = "challengeAcknowledged";
    } else return;
    events.push({ turnId, itemId: item.id, kind, at, index: order.length });
    order.push(null);
  }

  function approval(id, turnId, at) {
    requireFrame(!pending.has(id));
    pending.set(id, { turnId, at });
  }

  function decision({ id, result, error }, order, finished) {
    const request = pending.get(id);
    if (!request) return;
    pending.set(id, null);
    if (finished.has(request.turnId) || error !== undefined || result?.decision !== "decline") return;
    events.push({ ...request, kind: "commandApprovalDeclined", index: order.length });
    order.push(null);
  }

  function summary(order) {
    const seen = new Set();
    let commandItemStarts = 0;
    let acknowledgments = 0;
    let replays = 0;
    let refusals = 0;
    for (const { turnId, itemId, kind, at, index } of events) {
      const linked = links.has(turnId) && links.get(turnId) < at;
      if (kind === "commandApprovalDeclined") {
        if (linked) {
          order[index] = kind;
          refusals++;
        }
        continue;
      }
      const key = JSON.stringify([turnId, itemId, kind]);
      const replay = seen.has(key);
      seen.add(key);
      if (!linked) continue;
      if (replay) {
        order[index] = "itemReplay";
        replays++;
        continue;
      }
      order[index] = kind;
      if (kind === "commandItemStarted") commandItemStarts++;
      else acknowledgments++;
    }
    return { requests: sends.size, extraCopies, commandItemStarts, acknowledgments, replays, refusals };
  }

  return { sent, link, item, approval, decision, summary };
}
