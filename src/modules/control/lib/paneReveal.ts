import type { Tab } from "@/modules/tabs";
import { hasLeaf } from "@/modules/terminal/lib/panes";

export type RevealState = "input" | "running" | "done" | "idle";
export type RevealTone = "input" | "running" | "done" | "neutral";

export type PaneRevealRequest = {
  paneId: number;
  state: RevealState | null;
};

const STATES: readonly RevealState[] = ["input", "running", "done", "idle"];

export class PaneRevealError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

export function parsePaneReveal(params: unknown): PaneRevealRequest {
  if (typeof params !== "object" || params === null) {
    throw new PaneRevealError(
      "invalid_params",
      "reveal parameters are required",
    );
  }
  const value = params as Record<string, unknown>;
  const paneId = value.pane_id;
  if (
    typeof paneId !== "number" ||
    !Number.isSafeInteger(paneId) ||
    paneId < 0
  ) {
    throw new PaneRevealError("invalid_params", "pane_id must be a pane id");
  }
  const state = value.state;
  if (state === undefined || state === null) return { paneId, state: null };
  if (!STATES.includes(state as RevealState)) {
    throw new PaneRevealError("invalid_params", "unknown state");
  }
  return { paneId, state: state as RevealState };
}

/** Terax's own view of the pane wins when it knows the agent is waiting. */
export function revealTone(
  state: RevealState | null,
  phase: "working" | "attention" | "finished" | "idle" | undefined,
): RevealTone {
  if (phase === "attention" || state === "input") return "input";
  if (state === "done" || phase === "finished") return "done";
  if (state === "running" || phase === "working") return "running";
  return "neutral";
}

export function tabOfLeaf(tabs: readonly Tab[], leafId: number): Tab | null {
  return (
    tabs.find((t) => t.kind === "terminal" && hasLeaf(t.paneTree, leafId)) ??
    null
  );
}
