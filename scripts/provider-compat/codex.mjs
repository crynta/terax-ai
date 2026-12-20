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
export function codexTrace(threadId) {
  requireFrame(identifier(threadId));
  const requests = new Map();
  const messages = new Set();
  const mapped = new Set();
  const started = new Set();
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
    if (method !== "turn/start" && method !== "turn/interrupt") return;
    requireFrame(requestId(id) && !requests.has(id) && params?.threadId === threadId);
    if (method === "turn/start") {
      const clientId = params.clientUserMessageId;
      requireFrame(Array.isArray(params.input) && (clientId == null || identifier(clientId)));
      if (clientId != null) {
        if (messages.has(clientId)) repeatedClientIds++;
        messages.add(clientId);
      }
    } else {
      requireFrame(identifier(params.turnId));
    }
    requests.set(id, method);
    order.push(method);
  }

  function reply({ id, result, error }) {
    requireFrame(requestId(id) && (result === undefined) !== (error === undefined));
    const method = requests.get(id);
    if (!method) {
      unmatchedReplies++;
      return;
    }
    if (error !== undefined) {
      requireFrame(Number.isSafeInteger(error?.code) && typeof error.message === "string");
      order.push("JSONRPCError");
    } else if (method === "turn/start") {
      checkTurn(result?.turn);
      mapped.add(result.turn.id);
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
    if (messages.has(item.clientId)) mapped.add(turnId);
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
        started.add(turn.id);
      } else {
        requireFrame(terminal.has(turn.status) && !finished.has(turn.id));
        finished.set(turn.id, turn.status);
      }
    } else if (method === "item/started" || method === "item/completed") {
      requireFrame(id === undefined && params?.threadId === threadId && identifier(params.turnId));
      const time = method === "item/started" ? params.startedAtMs : params.completedAtMs;
      requireFrame(Number.isSafeInteger(time));
      if (!observeItem(params.turnId, params.item)) return;
    } else if (method === "item/commandExecution/requestApproval") {
      requireFrame(
        requestId(id) && params?.threadId === threadId && identifier(params.turnId) &&
        identifier(params.itemId) && Number.isSafeInteger(params.startedAtMs),
      );
    } else {
      return;
    }
    order.push(method);
  }

  function stop() {
    if (closed) throw new Error("Codex trace closed");
    closed = true;
    const acceptedTurns = [...started].filter((id) => mapped.has(id)).length;
    const ended = [...finished.keys()].filter((id) => started.has(id)).length;
    return {
      startRequests: order.filter((event) => event === "turn/start").length,
      repeatedClientIds,
      missingStartReplies: [...requests.values()].filter((method) => method === "turn/start").length,
      unmatchedReplies,
      acceptedTurns,
      duplicateStarts,
      unmappedTurns: started.size - acceptedTurns,
      mappedWithoutStart: mapped.size - acceptedTurns,
      unfinishedTurns: started.size - ended,
      completionsWithoutStart: finished.size - ended,
      outcomes: [...finished.values()],
      order: [...order],
    };
  }

  return { sent: record(sent), received: record(received), stop };
}
