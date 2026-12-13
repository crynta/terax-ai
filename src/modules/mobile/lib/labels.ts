import type { AlertTrouble } from "./status";

const CONNECTED_MS = 15_000;

function minutesAgo(ms: number): string {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  return `${hours} h ago`;
}

export function deviceActivity(lastSeenMs: number, now: number): string {
  const idle = Math.max(0, now - lastSeenMs);
  return idle < CONNECTED_MS ? "Connected" : `Active ${minutesAgo(idle)}`;
}

/** How long a pairing code stays usable, for the line under the QR code. */
export function pairingExpiry(expiresMs: number, now: number): string {
  const left = Math.max(0, expiresMs - now);
  if (left < 60_000)
    return "Works once, for one phone. Expires in under a minute.";
  return `Works once, for one phone. Expires in ${Math.ceil(left / 60_000)} min.`;
}

/** Why a phone left the list: unpairing for idleness is never silent. */
export function expiredNotice(notice: {
  label: string;
  unreached: boolean;
}): string {
  const told = notice.unreached
    ? " Terax could not send it the alert saying so."
    : "";
  return `${notice.label} was unpaired after 24 hours without opening Terax on it, so it gets no more alerts.${told} Show a new code to pair it again.`;
}

/** Why alerts are not reaching a phone, and what fixes it. `at` formats the time. */
export function alertTroubleNotice(
  trouble: { label: string; kind: AlertTrouble["kind"]; sinceMs: number },
  at: (ms: number) => string,
): string {
  if (trouble.kind === "gone") {
    return `${trouble.label} stopped accepting alerts; open Terax on the phone to turn them on again.`;
  }
  if (trouble.kind === "unsent") {
    return `Terax has not been able to send alerts to ${trouble.label} since ${at(trouble.sinceMs)}: it could not set up sending. Turning phone access off and on again may help; this clears when an alert arrives.`;
  }
  return `Alerts to ${trouble.label} have failed since ${at(trouble.sinceMs)}: Terax retried each for about ten minutes, then gave up on it. New alerts are still sent; this clears when one arrives.`;
}
