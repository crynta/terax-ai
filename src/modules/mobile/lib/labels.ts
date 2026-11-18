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
