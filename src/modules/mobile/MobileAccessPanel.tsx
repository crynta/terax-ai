import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { setMobileShareMac } from "@/modules/settings/store";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState } from "react";
import {
  alertTroubleNotice,
  deviceActivity,
  expiredNotice,
  pairingExpiry,
} from "./lib/labels";
import { type MobileStatus, phoneConnected } from "./lib/status";

const CLOUDFLARED_INSTALL = "brew install cloudflared";

type Props = {
  status: MobileStatus;
  onStatus: (status: MobileStatus) => void;
};

function useCopy(): [string | null, (key: string, text: string) => void] {
  const [copied, setCopied] = useState<string | null>(null);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(null), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  return [
    copied,
    (key, text) => {
      void navigator.clipboard.writeText(text).then(() => setCopied(key));
    },
  ];
}

export default function MobileAccessPanel({ status, onStatus }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [copied, copy] = useCopy();
  const shareMac = usePreferencesStore((s) => s.mobileShareMac);

  useEffect(() => {
    if (!status.running) return;
    const timer = setInterval(() => {
      setNow(Date.now());
      void invoke<MobileStatus>("mobile_status")
        .then(onStatus)
        .catch(() => {});
    }, 2000);
    return () => clearInterval(timer);
  }, [status.running, onStatus]);

  const qrSvg = status.pairing?.qrSvg ?? null;
  const qrSrc = useMemo(
    () =>
      qrSvg
        ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(qrSvg)}`
        : null,
    [qrSvg],
  );

  const start = async () => {
    onStatus(await invoke<MobileStatus>("mobile_start"));
  };

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const restart = () =>
    run(async () => {
      await invoke("mobile_stop");
      await start();
    });

  const pairNew = () =>
    run(async () => {
      onStatus(await invoke<MobileStatus>("mobile_pair_new"));
    });

  const revoke = (device: string) =>
    run(async () => {
      onStatus(await invoke<MobileStatus>("mobile_revoke", { device }));
    });

  const { tunnel, pairing, devices, expired, alertTrouble } = status;
  const connected = phoneConnected(status, now);

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-start justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <span className="font-medium text-foreground">Phone access</span>
          <span className="text-muted-foreground text-xs">
            {!status.running
              ? "Watch and control terminals from your phone"
              : connected
                ? "Phone connected"
                : tunnel.state !== "ready"
                  ? "Preparing secure link"
                  : pairing
                    ? "Scan the code with your phone camera"
                    : devices.length > 0
                      ? `${devices.length} paired ${devices.length === 1 ? "phone" : "phones"}`
                      : "Show a new code to pair a phone"}
          </span>
        </div>
        {status.running && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() => void run(() => invoke("mobile_stop"))}
          >
            Turn off
          </Button>
        )}
      </div>

      {!status.running && (
        <>
          <p className="text-muted-foreground text-xs leading-relaxed">
            Creates a link through a Cloudflare tunnel that works from any
            network. Requests are encrypted between Terax and your phone, so
            Cloudflare relays scrambled data. Each phone pairs once with a code,
            and pairs again after phone access restarts. Private tabs stay
            hidden.
          </p>
          <Button disabled={busy} onClick={() => void run(start)}>
            {busy ? <Spinner /> : null}
            Turn on
          </Button>
        </>
      )}

      {status.running && tunnel.state === "starting" && (
        <div className="flex h-40 items-center justify-center gap-2 text-muted-foreground text-xs">
          <Spinner />{" "}
          {tunnel.publicUrl
            ? "Waiting for the address to go live"
            : "Creating tunnel"}
        </div>
      )}

      {status.running && tunnel.state === "ready" && (
        <>
          {pairing && qrSrc ? (
            <>
              <div className="flex justify-center rounded-2xl bg-white p-2">
                <img
                  src={qrSrc}
                  alt="QR code that pairs a phone with Terax"
                  className="size-52"
                  draggable={false}
                />
              </div>
              <div className="flex gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  className="flex-1"
                  onClick={() => copy("link", pairing.link)}
                >
                  {copied === "link" ? "Copied" : "Copy link"}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => void pairNew()}
                  title="Replace this code with a new one"
                >
                  New code
                </Button>
              </div>
              <p className="text-muted-foreground text-xs">
                {pairingExpiry(pairing.expiresMs, now)}
              </p>
            </>
          ) : (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void pairNew()}
            >
              {devices.length > 0 ? "Pair another phone" : "Show a new code"}
            </Button>
          )}
          {alertTrouble.length > 0 && (
            <ul className="flex flex-col gap-1">
              {alertTrouble.map((trouble) => (
                <li
                  key={`${trouble.label}-${trouble.kind}-${trouble.sinceMs}`}
                  className="rounded-lg bg-muted px-2.5 py-1.5 text-foreground text-xs leading-relaxed"
                >
                  {alertTroubleNotice(trouble, (ms) =>
                    new Date(ms).toLocaleTimeString([], {
                      hour: "2-digit",
                      minute: "2-digit",
                    }),
                  )}
                </li>
              ))}
            </ul>
          )}
          {expired.length > 0 && (
            <ul className="flex flex-col gap-1">
              {expired.map((notice) => (
                <li
                  key={`${notice.label}-${notice.atMs}`}
                  className="rounded-lg bg-muted px-2.5 py-1.5 text-muted-foreground text-xs leading-relaxed"
                >
                  {expiredNotice(notice)}
                </li>
              ))}
            </ul>
          )}
          {devices.length > 0 && (
            <ul className="flex flex-col gap-1">
              {devices.map((device) => (
                <li
                  key={device.id}
                  className="flex items-center justify-between gap-2 rounded-lg bg-muted px-2.5 py-1.5 text-xs"
                >
                  <div className="flex min-w-0 flex-col">
                    <span className="truncate text-foreground">
                      {device.label}
                    </span>
                    <span className="text-muted-foreground">
                      {deviceActivity(device.lastSeenMs, now)}
                    </span>
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => void revoke(device.id)}
                    title="Disconnect this phone. It needs a new code to come back."
                  >
                    Remove
                  </Button>
                </li>
              ))}
            </ul>
          )}
          {tunnel.error && (
            <p className="text-amber-500 text-xs leading-relaxed">
              {tunnel.error}
            </p>
          )}
          <span className="truncate text-muted-foreground text-xs">
            {tunnel.publicUrl}
          </span>
        </>
      )}

      {status.running && tunnel.state === "missing" && (
        <div className="flex flex-col gap-2 text-xs">
          <p className="text-muted-foreground leading-relaxed">
            The tunnel needs cloudflared. Install it, then try again.
          </p>
          <button
            type="button"
            onClick={() => copy("install", CLOUDFLARED_INSTALL)}
            className="rounded-lg bg-muted px-2.5 py-2 text-left font-mono text-foreground hover:bg-accent"
          >
            {copied === "install" ? "Copied" : CLOUDFLARED_INSTALL}
          </button>
          <Button size="sm" disabled={busy} onClick={() => void restart()}>
            Try again
          </Button>
        </div>
      )}

      {status.running && tunnel.state === "failed" && (
        <div className="flex flex-col gap-2 text-xs">
          <p className="break-words text-destructive leading-relaxed">
            {tunnel.error ?? "The link stopped."}
          </p>
          <Button size="sm" disabled={busy} onClick={() => void restart()}>
            Try again
          </Button>
        </div>
      )}

      <div className="flex items-start justify-between gap-3 rounded-lg bg-muted px-2.5 py-2 text-xs">
        <span className="flex min-w-0 flex-col gap-0.5">
          <span className="text-foreground">Share MenuTools data</span>
          <span className="text-muted-foreground leading-relaxed">
            Agent sessions, Mac stats, Rest mode and power controls. Off keeps
            the phone to terminals only.
          </span>
        </span>
        <Switch
          size="sm"
          className="mt-0.5"
          checked={shareMac}
          onCheckedChange={(value) => void setMobileShareMac(value)}
          aria-label="Share MenuTools data with phones"
        />
      </div>

      {error && <p className="text-destructive text-xs">{error}</p>}
    </div>
  );
}
