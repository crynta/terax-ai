export type TunnelState = "off" | "starting" | "ready" | "missing" | "failed";

/** `quick`: a Cloudflare quick tunnel. `relay`: the user's own server over `ssh -R`. */
export type TunnelKind = "quick" | "relay";

export type TelegramStatus = {
  tokenSet: boolean;
  ownerSet: boolean;
  signIn: boolean;
  /** Telegram alerts have failed since then, until one is delivered. */
  alertTrouble: { sinceMs: number; error: string } | null;
};

export type AlertChannels = { app: boolean; telegram: boolean };

export type MobileStatus = {
  running: boolean;
  tunnel: {
    state: TunnelState;
    publicUrl: string | null;
    error: string | null;
    kind: TunnelKind;
    /** What the tunnel is doing right now while it is not ready ("Retrying in 8 s"). */
    detail: string | null;
  };
  telegram: TelegramStatus;
  alerts: AlertChannels;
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
    kind: "quick",
    detail: null,
  },
  telegram: {
    tokenSet: false,
    ownerSet: false,
    signIn: false,
    alertTrouble: null,
  },
  alerts: { app: true, telegram: false },
  pairing: null,
  devices: [],
  expired: [],
  alertTrouble: [],
  lastClientMs: null,
};

const CLIENT_ACTIVE_MS = 15_000;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function text(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

function telegramFrom(value: unknown): TelegramStatus {
  if (!isRecord(value)) return MOBILE_OFF.telegram;
  const trouble = value.alertTrouble;
  return {
    tokenSet: value.tokenSet === true,
    ownerSet: value.ownerSet === true,
    signIn: value.signIn === true,
    alertTrouble:
      isRecord(trouble) && typeof trouble.sinceMs === "number"
        ? { sinceMs: trouble.sinceMs, error: text(trouble.error) ?? "" }
        : null,
  };
}

/**
 * A status from native with the newer fields filled in when absent, so a reply shaped by an
 * older or partial build never leaves the panel reading `undefined`.
 */
export function normalizeStatus(raw: unknown): MobileStatus {
  if (!isRecord(raw) || !isRecord(raw.tunnel)) return MOBILE_OFF;
  const status = raw as MobileStatus;
  const tunnel = raw.tunnel;
  const alerts = isRecord(raw.alerts) ? raw.alerts : null;
  return {
    ...status,
    tunnel: {
      ...status.tunnel,
      kind: tunnel.kind === "relay" ? "relay" : "quick",
      detail: text(tunnel.detail),
    },
    telegram: telegramFrom(raw.telegram),
    alerts: {
      app: alerts?.app !== false,
      telegram: alerts?.telegram === true,
    },
    devices: Array.isArray(raw.devices) ? status.devices : [],
    expired: Array.isArray(raw.expired) ? status.expired : [],
    alertTrouble: Array.isArray(raw.alertTrouble) ? status.alertTrouble : [],
  };
}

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
  if (phones === 0) {
    return status.alerts.telegram && status.telegram.alertTrouble
      ? "Phone access: Telegram alerts are failing"
      : null;
  }
  return phones === 1
    ? "Phone access: alerts are not reaching a phone"
    : `Phone access: alerts are not reaching ${phones} phones`;
}
