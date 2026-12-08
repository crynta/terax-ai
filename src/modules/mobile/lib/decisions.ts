import type { AgentHookEvent } from "@/modules/agents/model";
import { MobileRequestError } from "./protocol";

/** A permission request an agent is holding open for an answer from Terax. */
export type PhoneDecision = {
  id: string;
  leaf: number;
  agent: string;
  tool: string;
  preview: string;
  /** "Always allow" choices the agent offers, by label. */
  suggestions: string[];
  at: number;
};

/** The answer a phone gives, in the shape `resolveAgentDecision` takes. */
export type PhoneAnswer =
  | { behavior: "allow"; remember?: number }
  | { behavior: "deny" };

const MAX_DECISIONS = 32;
const MAX_SUGGESTIONS = 4;
const MAX_PREVIEW = 2048;

// After these a pane has no open request; the native side releases them too.
const SETTLING: ReadonlySet<AgentHookEvent["kind"]> = new Set([
  "prompt",
  "stop",
  "stop-failure",
  "interrupt",
  "session-start",
  "session-end",
]);

/** The pending requests after one agent event. Returns the same array when nothing changed. */
export function applyDecisionEvent(
  pending: readonly PhoneDecision[],
  event: AgentHookEvent,
): readonly PhoneDecision[] {
  const id = event.permission?.requestId;
  if (event.kind === "permission-request" && id && event.permission) {
    if (pending.some((item) => item.id === id)) return pending;
    const next: PhoneDecision = {
      id,
      leaf: event.paneId,
      agent: event.agent,
      tool: event.permission.tool,
      preview: event.permission.inputPreview.slice(0, MAX_PREVIEW),
      suggestions: (event.permission.suggestions ?? [])
        .map((suggestion) => suggestion.label)
        .slice(0, MAX_SUGGESTIONS),
      at: event.at,
    };
    return [...pending, next].slice(-MAX_DECISIONS);
  }
  if (event.kind === "permission-resolved" && id) {
    return pending.some((item) => item.id === id)
      ? pending.filter((item) => item.id !== id)
      : pending;
  }
  if (SETTLING.has(event.kind)) {
    return pending.some((item) => item.leaf === event.paneId)
      ? pending.filter((item) => item.leaf !== event.paneId)
      : pending;
  }
  return pending;
}

/** Requests in the terminals a phone may see, oldest first. */
export function visibleDecisions(
  pending: readonly PhoneDecision[],
  leaves: ReadonlySet<number>,
): PhoneDecision[] {
  return pending.filter((item) => leaves.has(item.leaf));
}

/**
 * A phone's answer: `{ leaf, request, behavior: "allow" | "deny", remember? }`.
 * The request must be open in that terminal, and `remember` must name one of
 * its suggestions.
 */
export function parseDecide(
  params: unknown,
  pending: readonly PhoneDecision[],
  leaves: ReadonlySet<number>,
): { id: string; answer: PhoneAnswer } {
  if (typeof params !== "object" || params === null || Array.isArray(params)) {
    throw new MobileRequestError("parameters must be an object");
  }
  const value = params as Record<string, unknown>;
  const decision = pending.find(
    (item) =>
      item.id === value.request &&
      item.leaf === value.leaf &&
      leaves.has(item.leaf),
  );
  if (!decision)
    throw new MobileRequestError("This request was already answered.");
  if (value.behavior === "deny")
    return { id: decision.id, answer: { behavior: "deny" } };
  if (value.behavior !== "allow")
    throw new MobileRequestError("unknown answer");
  if (value.remember === undefined || value.remember === null) {
    return { id: decision.id, answer: { behavior: "allow" } };
  }
  const remember = value.remember;
  if (
    typeof remember !== "number" ||
    !Number.isSafeInteger(remember) ||
    remember < 0 ||
    remember >= decision.suggestions.length
  ) {
    throw new MobileRequestError("unknown suggestion");
  }
  return { id: decision.id, answer: { behavior: "allow", remember } };
}

/** The open request of a pane a phone alert can describe, newest first. */
export function latestDecision(
  pending: readonly PhoneDecision[],
  leaf: number,
): PhoneDecision | null {
  for (let i = pending.length - 1; i >= 0; i -= 1) {
    if (pending[i].leaf === leaf) return pending[i];
  }
  return null;
}

/** "Bash: npm test" for a notification body, on one line. */
export function decisionSummary(decision: PhoneDecision): string {
  const preview = decision.preview.replace(/\s+/g, " ").trim();
  return preview ? `${decision.tool}: ${preview}` : decision.tool;
}
