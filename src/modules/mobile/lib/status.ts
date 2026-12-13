export type TunnelState = "off" | "starting" | "ready" | "missing" | "failed";

export type MobileStatus = {
  running: boolean;
  tunnel: {
    state: TunnelState;
    publicUrl: string | null;
    error: string | null;
  };
  pairing: { link: string; qrSvg: string | null; expiresMs: number } | null;
  devices: MobileDevice[];
  /** Phones unpaired because their page was not opened for a day, until the next code. */
  expired: ExpiredDevice[];
  /** Paired phones alerts are not reaching, and why. */
  alertTrouble: AlertTrouble[];
  lastClientMs: number | null;
};

export type AlertTrouble = {
  label: string;
  kind: "gone" | "failing" | "unsent";
  sinceMs: number;
};

export type ExpiredDevice = {
  label: string;
  atMs: number;
  /** The alert telling the phone why could not be sent or never arrived. */
  unreached: boolean;
};

export type MobileDevice = {
  id: string;
  label: string;
  pairedMs: number;
  lastSeenMs: number;
};

export const MOBILE_STATUS_EVENT = "terax:mobile-status";

export const MOBILE_OFF: MobileStatus = {
  running: false,
  tunnel: {
    state: "off",
    publicUrl: null,
    error: null,
  },
  pairing: null,
  devices: [],
  expired: [],
  alertTrouble: [],
  lastClientMs: null,
};

const CLIENT_ACTIVE_MS = 15_000;

export function phoneConnected(status: MobileStatus, now: number): boolean {
  return (
    status.running &&
    status.lastClientMs !== null &&
    now - status.lastClientMs < CLIENT_ACTIVE_MS
  );
}

/**
 * What the header button says while alerts are not reaching a phone (a dropped subscription,
 * failing or unsent alerts, or an unpaired phone that could not be told), or null.
 */
export function alertWarning(status: MobileStatus): string | null {
  if (!status.running) return null;
  const phones =
    status.alertTrouble.length +
    status.expired.filter((notice) => notice.unreached).length;
  if (phones === 0) return null;
  return phones === 1
    ? "Phone access: alerts are not reaching a phone"
    : `Phone access: alerts are not reaching ${phones} phones`;
}
