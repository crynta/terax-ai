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
    if (method !== "turn/start" && method !== "turn/interrupt") return;
    requireFrame(requestId(id) && !requests.has(id) && params?.threadId === threadId);
    if (method === "turn/start") {
      const clientId = params.clientUserMessageId;
      requireFrame(Array.isArray(params.input) && (clientId == null || identifier(clientId)));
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

  function link(turnId, sentAt) {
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
    if (messages.has(item.clientId)) link(turnId, messages.get(item.clientId));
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
      order: [...order],
    };
  }

  return { sent: record(sent), received: record(received), stop };
}
