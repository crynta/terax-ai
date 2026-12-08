import { invoke } from "@tauri-apps/api/core";

export type PhoneAlert = {
  kind: "attention" | "finished";
  title: string;
  body?: string;
  leaf: number;
  /** Agent id (`claude`, `codex`, ...): the phone's icon and per-agent filter. */
  agent?: string;
};

/**
 * Offers an agent alert to paired phones that turned notifications on. The
 * native side drops it at once when phone access is off, no phone subscribed,
 * or a phone is looking at the page right now.
 */
export function notifyPhone(alert: PhoneAlert): void {
  void invoke("mobile_push", { alert }).catch(() => {});
}

// Terax marks an agent "waiting" both when it asks something and when it only
// finished its turn; the phone tells them apart by the last such signal of each
// pane, recorded whether or not it was routed (Orchestra workers are not).
const lastSignal = new Map<number, PhoneAlert["kind"]>();

export function recordAgentSignal(
  leaf: number,
  kind: PhoneAlert["kind"],
): void {
  lastSignal.set(leaf, kind);
}

export function forgetAgentSignal(leaf: number): void {
  lastSignal.delete(leaf);
}

/** True when this pane's agent last asked for input rather than finishing. */
export function agentAskedLast(leaf: number): boolean {
  return lastSignal.get(leaf) === "attention";
}
