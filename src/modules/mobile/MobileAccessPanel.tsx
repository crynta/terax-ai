import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  setMobileAlertsApp,
  setMobileAlertsTelegram,
  setMobileShareMac,
} from "@/modules/settings/store";
import { Settings01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState } from "react";
import { MobileAccessSettings } from "./MobileAccessSettings";
import {
  connectionChanged,
  mobileStartArgs,
  panelSubtitle,
  startKey,
  statusTone,
  telegramGap,
  tunnelProgress,
} from "./lib/config";
import {
  alertTroubleNotice,
  deviceActivity,
  expiredNotice,
  pairingExpiry,
} from "./lib/labels";
import {
  type MobileStatus,
  normalizeStatus,
  phoneConnected,
} from "./lib/status";

const CLOUDFLARED_INSTALL = "brew install cloudflared";

type Props = {
  status: MobileStatus;
  onStatus: (status: MobileStatus) => void;
};

/** The connection this window last started phone access with; survives closing the panel. */
let startedWith: string | null = null;

const DOT: Record<ReturnType<typeof statusTone>, string> = {
  off: "bg-muted-foreground/40",
  ready: "bg-emerald-500",
  busy: "bg-amber-500",
  failed: "bg-destructive",
};

/** A native message ends with its own full stop; text appended after it must not add another. */
function sentence(text: string): string {
  return text.trim().replace(/\.+$/, "");
}

function timeOf(ms: number): string {
  return new Date(ms).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function SwitchRow({
  title,
  detail,
  checked,
  onChange,
  children,
}: {
  title: string;
  detail: string;
  checked: boolean;
  onChange: (value: boolean) => void;
  children?: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-start justify-between gap-3">
        <span className="flex min-w-0 flex-col gap-0.5">
          <span className="text-foreground">{title}</span>
          <span className="text-muted-foreground leading-relaxed">
            {detail}
          </span>
        </span>
        <Switch
          size="sm"
          className="mt-0.5"
          checked={checked}
          onCheckedChange={onChange}
          aria-label={title}
        />
      </div>
      {children}
    </div>
  );
}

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
  const prefs = usePreferencesStore();
  const [editing, setEditing] = useState(false);
  const [showAllErrors, setShowAllErrors] = useState(false);
  const [tokenSet, setTokenSet] = useState<boolean | null>(null);
  const startArgs = mobileStartArgs(prefs);

  useEffect(() => {
    let live = true;
    void invoke<boolean>("mobile_telegram_has_token")
      .then((set) => {
        if (live) setTokenSet(set === true);
      })
      .catch(() => {
        if (live) setTokenSet(false);
      });
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    if (!status.running) return;
    const timer = setInterval(() => {
      setNow(Date.now());
      void invoke<unknown>("mobile_status")
        .then((raw) => onStatus(normalizeStatus(raw)))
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

  /** A relay to fix opens the settings with every error shown instead of starting. */
  const blocked = (): boolean => {
    if (startArgs.ok) return false;
    setShowAllErrors(true);
    setEditing(true);
    setError("Fill in the server fields first.");
    return true;
  };

  const start = async (): Promise<void> => {
    if (!startArgs.ok) return;
    const status = normalizeStatus(
      await invoke<unknown>("mobile_start", startArgs.args),
    );
    startedWith = startKey(startArgs.args);
    onStatus(status);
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

  const turnOn = () => {
    if (!blocked()) void run(start);
  };

  const restart = () => {
    if (blocked()) return;
    void run(async () => {
      await invoke("mobile_stop");
      await start();
    });
  };

  const retryNow = () =>
    run(async () => {
      onStatus(normalizeStatus(await invoke<unknown>("mobile_retry_tunnel")));
    });

  const pairNew = () =>
    run(async () => {
      onStatus(normalizeStatus(await invoke<unknown>("mobile_pair_new")));
    });

  const revoke = (device: string) =>
    run(async () => {
      onStatus(
        normalizeStatus(await invoke<unknown>("mobile_revoke", { device })),
      );
    });

  const { tunnel, pairing, devices, expired, alertTrouble, telegram } = status;
  const connected = phoneConnected(status, now);
  const relay = tunnel.kind === "relay";
  const restartNeeded =
    startArgs.ok && connectionChanged(status, startArgs.args, startedWith);
  const gap = prefs.mobileAlertsTelegram ? telegramGap(prefs, tokenSet) : null;

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2.5">
        <span
          aria-hidden
          className={cn(
            "size-2 shrink-0 rounded-full",
            DOT[statusTone(status)],
          )}
        />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="font-medium text-foreground text-sm">
            Phone access
          </span>
          <span
            className="truncate text-muted-foreground text-xs"
            title={panelSubtitle(status, prefs, connected)}
          >
            {panelSubtitle(status, prefs, connected)}
          </span>
        </div>
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                size="icon-sm"
                variant={editing ? "secondary" : "ghost"}
                aria-label="Settings"
                aria-expanded={editing}
                onClick={() => setEditing((value) => !value)}
              >
                <HugeiconsIcon icon={Settings01Icon} size={16} />
              </Button>
            </TooltipTrigger>
            <TooltipContent>Settings</TooltipContent>
          </Tooltip>
        </TooltipProvider>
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

      {editing && (
        <MobileAccessSettings
          status={status}
          tokenSet={tokenSet}
          onTokenSet={setTokenSet}
          showAllErrors={showAllErrors}
          restartNeeded={restartNeeded}
          busy={busy}
          onRestart={restart}
        />
      )}

      {!status.running && (
        <>
          <p className="text-muted-foreground text-xs leading-relaxed">
            {prefs.mobileTransport === "relay"
              ? "Opens a link through your own server over SSH. "
              : "Opens a private link through Cloudflare that works from any network. "}
            Terminal traffic is encrypted end to end, so{" "}
            {prefs.mobileTransport === "relay" ? "your server" : "Cloudflare"}{" "}
            cannot read it. Each phone pairs once with a code, and again after
            phone access restarts. Private tabs stay hidden.
          </p>
          <Button disabled={busy} onClick={turnOn}>
            {busy ? <Spinner /> : null}
            Turn on
          </Button>
        </>
      )}

      {status.running && tunnel.state === "starting" && (
        <div className="flex h-32 flex-col items-center justify-center gap-2 text-center text-muted-foreground text-xs">
          <Spinner />
          <span className="break-words">{tunnelProgress(status)}</span>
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
                  {alertTroubleNotice(trouble, timeOf)}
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
          {relay ? (
            <p className="break-words text-muted-foreground leading-relaxed">
              {tunnel.error ??
                "Own server needs ssh, which was not found on this Mac."}
            </p>
          ) : (
            <>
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
            </>
          )}
          <Button size="sm" disabled={busy} onClick={restart}>
            Try again
          </Button>
        </div>
      )}

      {status.running && tunnel.state === "failed" && (
        <div className="flex flex-col gap-2 text-xs">
          <p className="break-words text-destructive leading-relaxed">
            {tunnel.error ?? "The link stopped."}
          </p>
          {tunnel.detail && (
            <p className="text-muted-foreground">{tunnel.detail}</p>
          )}
          <Button size="sm" disabled={busy} onClick={() => void retryNow()}>
            Retry now
          </Button>
          <p className="text-muted-foreground leading-relaxed">
            {relay
              ? "The address stays the same, so paired phones stay paired."
              : "A new Cloudflare link has a new address, so phones pair again with a new code."}
          </p>
        </div>
      )}

      <div className="flex flex-col gap-2.5 rounded-lg bg-muted px-2.5 py-2 text-xs">
        <SwitchRow
          title="App notifications"
          detail="Alerts on paired phones when an agent needs you or finishes."
          checked={prefs.mobileAlertsApp}
          onChange={(value) => void setMobileAlertsApp(value)}
        />
        <SwitchRow
          title="Telegram notifications"
          detail="The same alerts as messages from your bot while phone access is on. Telegram can read their text."
          checked={prefs.mobileAlertsTelegram}
          onChange={(value) => void setMobileAlertsTelegram(value)}
        >
          {gap && (
            <button
              type="button"
              className="self-start text-left text-amber-600 underline-offset-2 hover:underline dark:text-amber-500"
              onClick={() => setEditing(true)}
            >
              {gap}
            </button>
          )}
          {prefs.mobileAlertsTelegram && telegram.alertTrouble && (
            <p className="break-words text-destructive leading-relaxed">
              Telegram alerts have failed since{" "}
              {timeOf(telegram.alertTrouble.sinceMs)}
              {telegram.alertTrouble.error
                ? `: ${sentence(telegram.alertTrouble.error)}`
                : ""}
              . This clears when one is delivered.
            </p>
          )}
        </SwitchRow>
        <SwitchRow
          title="Share MenuTools data"
          detail="Agent sessions, Mac stats, Rest mode and power controls. Off keeps the phone to terminals only."
          checked={prefs.mobileShareMac}
          onChange={(value) => void setMobileShareMac(value)}
        />
      </div>

      {error && <p className="text-destructive text-xs">{error}</p>}
    </div>
  );
}
