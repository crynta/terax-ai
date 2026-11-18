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
  lastClientMs: number | null;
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
