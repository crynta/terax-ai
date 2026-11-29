import type { StateValue } from "@/core/stream";

export function record(value: StateValue | undefined) {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as ChatPart)
    : undefined;
}

export function string(value: StateValue | undefined) {
  return typeof value === "string" ? value : undefined;
}

export interface ChatMessage {
  id: string;
  role: string;
  parts: ChatPart[];
  turnError?: string;
  usage?: TokenUsage;
}

export type ChatPart = Readonly<Record<string, StateValue>>;

export function messagesFromHistory(messages: readonly StateValue[]) {
  const history: ChatMessage[] = [];
  for (const raw of messages) {
    const message = record(raw);
    const id = string(message?.id);
    const role = string(message?.role);
    if (!id || !role || !Array.isArray(message?.parts)) continue;
    history.push({
      id,
      role,
      turnError: string(message.teraxTurnError),
      usage: readUsage(record(message.metadata)?.usage),
      parts: message.parts.flatMap((part) => {
        const fields = record(part);
        return fields ? [fields] : [];
      }),
    });
  }
  return history;
}

export interface TokenUsage {
  inputTokens?: number;
  outputTokens?: number;
  cachedInputTokens?: number;
}

function readUsage(raw: StateValue | undefined): TokenUsage | undefined {
  const fields = record(raw);
  if (!fields) return undefined;
  const count = (value: StateValue | undefined) =>
    typeof value === "number" && Number.isSafeInteger(value) && value >= 0
      ? value
      : undefined;
  return {
    inputTokens: count(fields.inputTokens),
    outputTokens: count(fields.outputTokens),
    cachedInputTokens: count(
      fields.cachedInputTokens ??
        record(fields.inputTokenDetails)?.cacheReadTokens,
    ),
  };
}

export function toolName(part: ChatPart) {
  const type = string(part.type);
  return type === "dynamic-tool"
    ? string(part.toolName)
    : type?.startsWith("tool-")
      ? type.slice(5)
      : undefined;
}

export function basename(path: string) {
  return path.split(/[/\\]/).at(-1) || path;
}

export function userContent(parts: ChatPart[]) {
  const chips: string[] = [];
  const text = parts
    .filter((part) => part.type === "text")
    .map((part) => string(part.text) ?? "")
    .join("\n")
    .replace(
      /^\s*<terax-command\s+name="([^"]+)"(?:\s+state="[^"]+")?\s*\/\s*>\s*/,
      (_, name: string) => {
        chips.push(`#${name}`);
        return "";
      },
    )
    .replace(
      /<selection source="(terminal|editor)">\n?([\s\S]*?)\n?<\/selection>/g,
      (_, source: string, selection: string) => {
        const lines = selection.trimEnd().split("\n").length;
        chips.push(
          `${source} selection · ${lines} ${lines === 1 ? "line" : "lines"}`,
        );
        return "";
      },
    )
    .replace(
      /<file name="([^"]+)"[^>]*>[\s\S]*?<\/file>/g,
      (_, name: string) => {
        chips.push(name);
        return "";
      },
    )
    .replace(
      /<snippet name="([^"]+)">[\s\S]*?<\/snippet>/g,
      (_, name: string) => {
        chips.push(`#${name}`);
        return "";
      },
    )
    .trim();
  return { text, chips };
}

export function lastIndex<T>(
  items: readonly T[],
  predicate: (item: T) => boolean,
): number {
  for (let index = items.length - 1; index >= 0; index--) {
    if (predicate(items[index])) return index;
  }
  return -1;
}

export interface TurnView {
  id: string;
  attempt: string;
  next: number;
  gap: boolean;
  status: "running" | "finished" | "failed";
  messages: ChatMessage[];
  approval?: ChatPart;
  pendingApproval?: { id: string; toolCallId: string };
  step?: string;
  error?: string;
  compacted?: number;
  checkpoint?: number;
  todoCall?: string;
  hitStepCap?: boolean;
}

export function readTurn(value: StateValue | undefined, previous?: TurnView) {
  const topic = record(value);
  const cursor = record(topic?.cursor);
  const id = string(cursor?.turnId);
  const first = cursor?.firstSequence;
  const next = cursor?.nextSequence;
  if (!topic || !id || typeof first !== "number" || typeof next !== "number") {
    return undefined;
  }
  const attempt = string(cursor?.attemptId) ?? id;
  const same = previous?.attempt === attempt ? previous : undefined;
  const start = same?.next ?? 0;
  const gap = Boolean(same?.gap) || first > start;
  const result: TurnView = {
    ...same,
    id,
    attempt,
    next,
    gap,
    checkpoint:
      typeof topic.checkpointSequence === "number"
        ? topic.checkpointSequence
        : undefined,
    status: same?.status ?? "running",
    messages: gap ? [] : (same?.messages ?? []),
  };
  for (let sequence = Math.max(start, first); sequence < next; sequence += 1) {
    const event = record(topic[String(sequence).padStart(20, "0")]);
    if (event) applyEvent(result, event);
  }
  if ("pendingApproval" in topic || cursor?.status) {
    const approval = record(topic.pendingApproval);
    const approvalId = string(approval?.id);
    const toolCallId = string(approval?.toolCallId);
    result.pendingApproval =
      approvalId && toolCallId ? { id: approvalId, toolCallId } : undefined;
    const approvedId = string(record(result.approval?.approval)?.id);
    if (approvalId !== approvedId) result.approval = undefined;
  }
  const status = cursor?.status;
  if (status === "running" || status === "finished" || status === "failed") {
    result.status = status;
  }
  if (result.status !== "running") {
    result.approval = undefined;
    result.pendingApproval = undefined;
  }
  return result;
}

function applyEvent(turn: TurnView, event: ChatPart) {
  const value = event.value;
  switch (event.type) {
    case "step":
      if (!turn.gap) {
        turn.messages = [
          ...turn.messages,
          { id: `${turn.id}:${value}`, role: "assistant", parts: [] },
        ];
      }
      return;
    case "stepLabel":
      turn.step = string(value);
      return;
    case "compacted":
      turn.compacted = typeof value === "number" ? value : undefined;
      return;
    case "finished":
      turn.status = "finished";
      turn.hitStepCap = record(value)?.hitStepCap === true;
      return;
    case "failed":
      turn.status = "failed";
      turn.error = string(value);
      return;
    case "approval":
      turn.approval = record(record(value)?.call);
      if (turn.approval) updatePart(turn, turn.approval);
      return;
    case "toolResult": {
      const part = record(value);
      if (!part) return;
      if (toolName(part) === "todo_write" && record(part.output)?.ok === true) {
        turn.todoCall = string(part.toolCallId);
      }
      if (turn.approval?.toolCallId === part.toolCallId) {
        turn.approval = undefined;
      }
      updatePart(turn, part);
      return;
    }
    case "wire":
      applyWire(turn, record(value));
      return;
  }
}

function applyWire(turn: TurnView, wire: ChatPart | undefined) {
  if (!wire || turn.gap) return;
  const data = record(wire.data);
  switch (wire.type) {
    case "usage": {
      const last = turn.messages.at(-1);
      if (last)
        turn.messages = [
          ...turn.messages.slice(0, -1),
          { ...last, usage: readUsage(wire.data) },
        ];
      return;
    }
    case "textDelta":
      appendText(turn, "text", string(wire.data) ?? "");
      return;
    case "reasoningDelta":
      appendText(turn, "reasoning", string(data?.text) ?? "");
      return;
    case "toolCallStart":
    case "toolCallReady": {
      const id = string(data?.id);
      const name = string(data?.name);
      if (!id || !name) return;
      const ready = wire.type === "toolCallReady";
      updatePart(turn, {
        type: `tool-${name}`,
        toolCallId: id,
        state: ready ? "input-available" : "input-streaming",
        ...(ready && data?.input !== undefined ? { input: data.input } : {}),
      });
      return;
    }
  }
}

function updateParts(
  turn: TurnView,
  update: (parts: ChatPart[]) => ChatPart[],
) {
  const last = turn.messages.at(-1);
  if (!last || turn.gap) return;
  turn.messages = [
    ...turn.messages.slice(0, -1),
    { ...last, parts: update(last.parts) },
  ];
}

function appendText(turn: TurnView, type: string, text: string) {
  updateParts(turn, (parts) => {
    const last = parts.at(-1);
    return last?.type === type
      ? [
          ...parts.slice(0, -1),
          { ...last, text: (string(last.text) ?? "") + text },
        ]
      : [...parts, { type, text }];
  });
}

function updatePart(turn: TurnView, part: ChatPart) {
  updateParts(turn, (parts) => {
    const index = parts.findIndex(
      (candidate) => candidate.toolCallId === part.toolCallId,
    );
    if (index < 0) return [...parts, part];
    const updated = parts.slice();
    updated[index] = part;
    return updated;
  });
}
