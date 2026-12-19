import type { MobileTransport } from "@/modules/settings/store";
import type { MobileStatus } from "./status";

/** The preferences phone access is configured from. */
export type MobilePrefs = {
  mobileTransport: MobileTransport;
  mobileRelayHost: string;
  mobileRelaySshPort: number | null;
  mobileRelayRemotePort: number;
  mobileRelayPublicUrl: string;
  mobileTelegramOwnerId: string;
  mobileTelegramSignIn: boolean;
  mobileAlertsApp: boolean;
  mobileAlertsTelegram: boolean;
};

export type RelayConfig = {
  host: string;
  sshPort: number | null;
  remotePort: number;
  publicUrl: string;
};

/** `mobile_start`'s `config` argument. */
export type MobileStartConfig = {
  transport: MobileTransport;
  relay: RelayConfig | null;
};

export type RelayField = "host" | "sshPort" | "remotePort" | "publicUrl";
export type RelayErrors = Partial<Record<RelayField, string>>;

const MAX_HOST = 253;
const MAX_URL = 2048;
const HOST = /^[A-Za-z0-9._@-]+$/;
const AUTHORITY = /^[A-Za-z0-9][A-Za-z0-9.-]*(:(\d{1,5}))?$/;
const OWNER_ID = /^\d{1,15}$/;

/** The relay's public URL as a bare https origin, or null when it is not one. */
export function normalizePublicUrl(url: string): string | null {
  const value = url.trim();
  if (value.length > MAX_URL || !value.startsWith("https://")) return null;
  const authority = value.slice("https://".length).replace(/\/+$/, "");
  const match = AUTHORITY.exec(authority);
  if (!match) return null;
  const port = match[2];
  if (port !== undefined && (Number(port) < 1 || Number(port) > 65535)) {
    return null;
  }
  return `https://${authority}`;
}

/** What is wrong with each relay field, worded for the form; empty when the relay can start. */
export function relayErrors(prefs: MobilePrefs): RelayErrors {
  const errors: RelayErrors = {};
  const host = prefs.mobileRelayHost.trim();
  if (host === "") {
    errors.host = "Enter the server: an alias from ~/.ssh/config or user@host.";
  } else if (
    host.length > MAX_HOST ||
    host.startsWith("-") ||
    !HOST.test(host)
  ) {
    errors.host =
      "Use letters, digits, dots, dashes, underscores and @ only, for example oracle or ubuntu@1.2.3.4. Put the ssh port in its own field.";
  }
  const sshPort = prefs.mobileRelaySshPort;
  if (sshPort !== null && (sshPort < 1 || sshPort > 65535)) {
    errors.sshPort = "SSH port is between 1 and 65535, or leave it empty.";
  }
  const remote = prefs.mobileRelayRemotePort;
  if (!Number.isInteger(remote) || remote < 1024 || remote > 65535) {
    errors.remotePort = "Remote port is between 1024 and 65535.";
  }
  if (prefs.mobileRelayPublicUrl.trim() === "") {
    errors.publicUrl = "Enter the address your server serves, https://...";
  } else if (normalizePublicUrl(prefs.mobileRelayPublicUrl) === null) {
    errors.publicUrl =
      "Public URL is an https address without a path, for example https://term.example.com";
  }
  return errors;
}

export type StartArgs =
  | { ok: true; args: { config: MobileStartConfig } }
  | { ok: false; errors: RelayErrors };

/** `mobile_start`'s arguments, or the relay fields to fix first. */
export function mobileStartArgs(prefs: MobilePrefs): StartArgs {
  if (prefs.mobileTransport !== "relay") {
    return {
      ok: true,
      args: { config: { transport: "cloudflare", relay: null } },
    };
  }
  const errors = relayErrors(prefs);
  if (Object.keys(errors).length > 0) return { ok: false, errors };
  return {
    ok: true,
    args: {
      config: {
        transport: "relay",
        relay: {
          host: prefs.mobileRelayHost.trim(),
          sshPort: prefs.mobileRelaySshPort,
          remotePort: prefs.mobileRelayRemotePort,
          publicUrl: normalizePublicUrl(prefs.mobileRelayPublicUrl) as string,
        },
      },
    },
  };
}

/** The key the running link was started with, to tell whether a config change needs a restart. */
export function startKey(args: { config: MobileStartConfig }): string {
  return JSON.stringify(args.config);
}

/** Why Telegram sign-in or alerts cannot work yet, or null when they can. */
export function telegramGap(
  prefs: MobilePrefs,
  tokenSet: boolean | null,
): string | null {
  const wanted = prefs.mobileTelegramSignIn || prefs.mobileAlertsTelegram;
  if (!wanted || tokenSet === null) return null;
  const owner = OWNER_ID.test(prefs.mobileTelegramOwnerId);
  if (!tokenSet && !owner) {
    return "Add a bot token and your Telegram user ID to use Telegram.";
  }
  if (!tokenSet) return "Add a bot token to use Telegram.";
  if (!owner) return "Add your Telegram user ID to use Telegram.";
  return null;
}

/** One line naming where phone access will be reachable while it is off. */
export function describeTarget(prefs: MobilePrefs): string {
  if (prefs.mobileTransport !== "relay") return "Private Cloudflare link";
  if (Object.keys(relayErrors(prefs)).length > 0) {
    return "Own server, not set up yet";
  }
  const origin = normalizePublicUrl(prefs.mobileRelayPublicUrl) ?? "";
  return `Own server, ${origin.slice("https://".length)}`;
}

export type StatusTone = "off" | "ready" | "busy" | "failed";

export function statusTone(status: MobileStatus): StatusTone {
  if (!status.running) return "off";
  if (status.tunnel.state === "ready") return "ready";
  if (status.tunnel.state === "starting") return "busy";
  return "failed";
}

/** The panel's subtitle: where the link is going, what it is doing, or who is on it. */
export function panelSubtitle(
  status: MobileStatus,
  prefs: MobilePrefs,
  connected: boolean,
): string {
  if (!status.running) return describeTarget(prefs);
  if (connected) return "Phone connected";
  const { tunnel, pairing, devices } = status;
  if (tunnel.state === "ready") {
    if (pairing) {
      return status.telegram.signIn
        ? "Scan the code, or sign in from Telegram"
        : "Scan the code with your phone camera";
    }
    if (devices.length > 0) {
      return `${devices.length} paired ${devices.length === 1 ? "phone" : "phones"}`;
    }
    return "Show a new code to pair a phone";
  }
  if (tunnel.state === "starting") return "Preparing secure link";
  return "Link unavailable";
}

/** What the link is doing while it starts: the tunnel's own progress line, else a default. */
export function tunnelProgress(status: MobileStatus): string {
  const { tunnel } = status;
  if (tunnel.detail) return tunnel.detail;
  if (tunnel.kind === "relay") return "Connecting to your server";
  return tunnel.publicUrl
    ? "Waiting for the address to go live"
    : "Creating tunnel";
}

/**
 * Whether the running link was started with another connection than the saved one, so applying
 * it needs a restart. `startedWith` is the `startKey` this window started it with; after a reload
 * it is unknown and the tunnel's kind and relay address decide.
 */
export function connectionChanged(
  status: MobileStatus,
  args: { config: MobileStartConfig },
  startedWith: string | null,
): boolean {
  if (!status.running) return false;
  if (startedWith !== null) return startedWith !== startKey(args);
  const kind = args.config.transport === "relay" ? "relay" : "quick";
  if (status.tunnel.kind !== kind) return true;
  const url = status.tunnel.publicUrl;
  return (
    kind === "relay" && url !== null && url !== args.config.relay?.publicUrl
  );
}
