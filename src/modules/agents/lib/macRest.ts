import { invoke } from "@tauri-apps/api/core";

const FRESH_MS = 5_000;

let last: { at: number; resting: Promise<boolean> } | null = null;

/**
 * True while MenuTools' Rest mode has the display off: an alert would light it
 * and play a sound for nobody. Asked only when an alert is about to go out; a
 * burst of alerts shares one answer.
 */
export function macResting(now = Date.now()): Promise<boolean> {
  if (last && now - last.at < FRESH_MS) return last.resting;
  const resting = invoke<boolean>("mac_rest_active").catch(() => false);
  last = { at: now, resting };
  return resting;
}

export function forgetMacRestForTests(): void {
  last = null;
}
