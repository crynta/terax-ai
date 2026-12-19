import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  type MobileTransport,
  setMobileRelayHost,
  setMobileRelayPublicUrl,
  setMobileRelayRemotePort,
  setMobileRelaySshPort,
  setMobileTelegramOwnerId,
  setMobileTelegramSignIn,
  setMobileTransport,
} from "@/modules/settings/store";
import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useId, useState } from "react";
import { type RelayErrors, type RelayField, relayErrors } from "./lib/config";
import type { MobileStatus } from "./lib/status";

type Props = {
  status: MobileStatus;
  /** Whether a bot token is in the keychain; null until known. */
  tokenSet: boolean | null;
  onTokenSet: (set: boolean) => void;
  /** Show every relay error, not only those of fields already edited (after a failed start). */
  showAllErrors: boolean;
  /** The saved connection differs from the running one. */
  restartNeeded: boolean;
  busy: boolean;
  onRestart: () => void;
};

const PORT_DIGITS = 5;

function digits(value: string, max: number): string {
  return value.replace(/\D/g, "").slice(0, max);
}

function Field({
  label,
  hint,
  error,
  children,
}: {
  label: string;
  hint?: string;
  error?: string;
  children: (id: string, describedBy: string | undefined) => ReactNode;
}) {
  const id = useId();
  const note = `${id}-note`;
  const text = error ?? hint;
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <label htmlFor={id} className="text-muted-foreground text-xs">
        {label}
      </label>
      {children(id, text ? note : undefined)}
      {text && (
        <p
          id={note}
          className={cn(
            "text-xs leading-relaxed",
            error ? "text-destructive" : "text-muted-foreground",
          )}
        >
          {text}
        </p>
      )}
    </div>
  );
}

function SwitchRow({
  title,
  detail,
  checked,
  onChange,
}: {
  title: string;
  detail: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <div className="flex items-start justify-between gap-3 text-xs">
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="text-foreground">{title}</span>
        <span className="text-muted-foreground leading-relaxed">{detail}</span>
      </span>
      <Switch
        size="sm"
        className="mt-0.5"
        checked={checked}
        onCheckedChange={onChange}
        aria-label={title}
      />
    </div>
  );
}

function TransportPicker({
  value,
  onChange,
}: {
  value: MobileTransport;
  onChange: (value: MobileTransport) => void;
}) {
  const options: { id: MobileTransport; label: string }[] = [
    { id: "cloudflare", label: "Cloudflare link" },
    { id: "relay", label: "Own server" },
  ];
  return (
    <fieldset
      aria-label="How phones reach Terax"
      className="m-0 grid min-w-0 grid-cols-2 gap-1 rounded-lg border-0 bg-muted p-0.5 text-xs"
    >
      {options.map((option) => (
        <button
          key={option.id}
          type="button"
          aria-pressed={value === option.id}
          onClick={() => onChange(option.id)}
          className={cn(
            "rounded-md px-2 py-1.5",
            value === option.id
              ? "bg-background text-foreground shadow-sm"
              : "text-muted-foreground hover:text-foreground",
          )}
        >
          {option.label}
        </button>
      ))}
    </fieldset>
  );
}

function RelayFields({
  errors,
  shown,
  onEdit,
}: {
  errors: RelayErrors;
  shown: (field: RelayField) => boolean;
  onEdit: (field: RelayField) => void;
}) {
  const host = usePreferencesStore((s) => s.mobileRelayHost);
  const sshPort = usePreferencesStore((s) => s.mobileRelaySshPort);
  const remotePort = usePreferencesStore((s) => s.mobileRelayRemotePort);
  const publicUrl = usePreferencesStore((s) => s.mobileRelayPublicUrl);
  const error = (field: RelayField) =>
    shown(field) ? errors[field] : undefined;
  return (
    <div className="flex flex-col gap-2">
      <div className="grid grid-cols-[1fr_5rem] gap-2">
        <Field
          label="SSH host"
          hint="An alias from ~/.ssh/config or user@host; keys come from your ssh setup."
          error={error("host")}
        >
          {(id, describedBy) => (
            <Input
              id={id}
              value={host}
              placeholder="oracle"
              spellCheck={false}
              autoComplete="off"
              aria-invalid={error("host") !== undefined}
              aria-describedby={describedBy}
              onChange={(e) => {
                onEdit("host");
                void setMobileRelayHost(e.target.value);
              }}
            />
          )}
        </Field>
        <Field label="SSH port" error={error("sshPort")}>
          {(id, describedBy) => (
            <Input
              id={id}
              inputMode="numeric"
              value={sshPort === null ? "" : String(sshPort)}
              placeholder="22"
              aria-invalid={error("sshPort") !== undefined}
              aria-describedby={describedBy}
              onChange={(e) => {
                onEdit("sshPort");
                const value = digits(e.target.value, PORT_DIGITS);
                void setMobileRelaySshPort(value === "" ? null : Number(value));
              }}
            />
          )}
        </Field>
      </div>
      <Field
        label="Remote port"
        hint="Where the tunnel listens on the server; point your reverse proxy at it."
        error={error("remotePort")}
      >
        {(id, describedBy) => (
          <Input
            id={id}
            inputMode="numeric"
            value={remotePort === 0 ? "" : String(remotePort)}
            placeholder="18022"
            aria-invalid={error("remotePort") !== undefined}
            aria-describedby={describedBy}
            onChange={(e) => {
              onEdit("remotePort");
              const value = digits(e.target.value, PORT_DIGITS);
              void setMobileRelayRemotePort(value === "" ? 0 : Number(value));
            }}
          />
        )}
      </Field>
      <Field label="Public URL" error={error("publicUrl")}>
        {(id, describedBy) => (
          <Input
            id={id}
            value={publicUrl}
            placeholder="https://term.example.com"
            spellCheck={false}
            autoComplete="off"
            aria-invalid={error("publicUrl") !== undefined}
            aria-describedby={describedBy}
            onChange={(e) => {
              onEdit("publicUrl");
              void setMobileRelayPublicUrl(e.target.value);
            }}
          />
        )}
      </Field>
    </div>
  );
}

function BotToken({
  tokenSet,
  onTokenSet,
}: {
  tokenSet: boolean | null;
  onTokenSet: (set: boolean) => void;
}) {
  const [draft, setDraft] = useState("");
  const [replacing, setReplacing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async (token: string | null) => {
    setSaving(true);
    setError(null);
    try {
      await invoke("mobile_telegram_set_token", { token });
      onTokenSet(token !== null);
      setDraft("");
      setReplacing(false);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const editing = tokenSet === false || replacing;
  return (
    <Field
      label="Bot token"
      hint={editing ? "From @BotFather. Kept in the Keychain." : undefined}
      error={error ?? undefined}
    >
      {(id, describedBy) =>
        editing ? (
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (draft.trim()) void save(draft.trim());
            }}
          >
            <Input
              id={id}
              type="password"
              value={draft}
              placeholder="Not set"
              autoComplete="off"
              spellCheck={false}
              aria-invalid={error !== null}
              aria-describedby={describedBy}
              onChange={(e) => setDraft(e.target.value)}
            />
            <Button
              type="submit"
              size="sm"
              variant="outline"
              disabled={saving || draft.trim() === ""}
            >
              {saving ? <Spinner /> : null}
              Save
            </Button>
            {replacing && (
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={() => {
                  setReplacing(false);
                  setDraft("");
                  setError(null);
                }}
              >
                Cancel
              </Button>
            )}
          </form>
        ) : (
          <div
            id={id}
            className="flex items-center justify-between gap-2 rounded-lg bg-muted px-2.5 py-1 text-xs"
          >
            <span className="text-foreground">
              {tokenSet === null ? "Checking" : "Saved in the Keychain"}
            </span>
            {tokenSet && (
              <span className="flex gap-1">
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => setReplacing(true)}
                >
                  Replace
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={saving}
                  onClick={() => void save(null)}
                >
                  Remove
                </Button>
              </span>
            )}
          </div>
        )
      }
    </Field>
  );
}

type TelegramAction = "mobile_telegram_test" | "mobile_telegram_send_signin";

function TelegramActions({
  status,
  configured,
}: {
  status: MobileStatus;
  configured: boolean;
}) {
  const signIn = usePreferencesStore((s) => s.mobileTelegramSignIn);
  const [pending, setPending] = useState<TelegramAction | null>(null);
  const [result, setResult] = useState<{
    ok: boolean;
    text: string;
  } | null>(null);

  const send = async (command: TelegramAction, done: string) => {
    setPending(command);
    setResult(null);
    try {
      await invoke(command);
      setResult({ ok: true, text: done });
    } catch (e) {
      setResult({ ok: false, text: String(e) });
    } finally {
      setPending(null);
    }
  };

  const ready = status.running && status.tunnel.state === "ready";
  const signInBlocked = !configured
    ? "Add the bot token and your user ID first."
    : !signIn
      ? "Turn on Sign in from Telegram first."
      : !ready
        ? "Turn on phone access and wait for the link first."
        : null;
  return (
    <div className="flex flex-col gap-1.5">
      <div className="grid grid-cols-2 gap-2">
        <Button
          size="sm"
          variant="outline"
          disabled={pending !== null || signInBlocked !== null}
          title={signInBlocked ?? "Send a sign-in button to your Telegram"}
          onClick={() =>
            void send(
              "mobile_telegram_send_signin",
              "Sign-in link sent. Open it in Telegram on your phone.",
            )
          }
        >
          {pending === "mobile_telegram_send_signin" ? <Spinner /> : null}
          Send sign-in link
        </Button>
        <Button
          size="sm"
          variant="ghost"
          disabled={pending !== null || !configured}
          title={
            configured
              ? "Send a test message to your Telegram"
              : "Add the bot token and your user ID first."
          }
          onClick={() =>
            void send("mobile_telegram_test", "Test message sent.")
          }
        >
          {pending === "mobile_telegram_test" ? <Spinner /> : null}
          Send test message
        </Button>
      </div>
      {signInBlocked && (
        <p className="text-muted-foreground text-xs">{signInBlocked}</p>
      )}
      {result && (
        <p
          role="status"
          className={cn(
            "break-words text-xs leading-relaxed",
            result.ok ? "text-muted-foreground" : "text-destructive",
          )}
        >
          {result.text}
        </p>
      )}
    </div>
  );
}

/** The connection (Cloudflare or own server) and Telegram setup, edited in place. */
export function MobileAccessSettings({
  status,
  tokenSet,
  onTokenSet,
  showAllErrors,
  restartNeeded,
  busy,
  onRestart,
}: Props) {
  const prefs = usePreferencesStore();
  const [edited, setEdited] = useState<ReadonlySet<RelayField>>(new Set());
  const errors = relayErrors(prefs);
  const relay = prefs.mobileTransport === "relay";
  const valid = !relay || Object.keys(errors).length === 0;
  const owner = prefs.mobileTelegramOwnerId;

  return (
    <div className="flex flex-col gap-3 rounded-lg border border-border p-2.5">
      <section className="flex flex-col gap-2" aria-label="Connection">
        <span className="font-medium text-foreground text-xs">Connection</span>
        <TransportPicker
          value={prefs.mobileTransport}
          onChange={(value) => void setMobileTransport(value)}
        />
        <p className="text-muted-foreground text-xs leading-relaxed">
          {relay
            ? "Terax keeps an SSH tunnel open to your server, which serves it at your HTTPS address. Your server cannot read terminal traffic."
            : "A Cloudflare tunnel with a new random address each time. No account needed. Requires cloudflared."}
        </p>
        {relay && (
          <RelayFields
            errors={errors}
            shown={(field) => showAllErrors || edited.has(field)}
            onEdit={(field) =>
              setEdited((current) =>
                current.has(field) ? current : new Set(current).add(field),
              )
            }
          />
        )}
        {restartNeeded && (
          <div className="flex flex-col gap-1.5 rounded-lg bg-muted px-2.5 py-2 text-xs">
            <p className="text-foreground leading-relaxed">
              Phone access is running on the previous connection. Applying
              restarts it: paired phones must scan a new code.
            </p>
            <Button
              size="sm"
              disabled={busy || !valid}
              title={valid ? undefined : "Fix the fields above first."}
              onClick={onRestart}
            >
              {busy ? <Spinner /> : null}
              Apply and restart
            </Button>
          </div>
        )}
      </section>

      <section className="flex flex-col gap-2" aria-label="Telegram">
        <span className="font-medium text-foreground text-xs">Telegram</span>
        <BotToken tokenSet={tokenSet} onTokenSet={onTokenSet} />
        <Field
          label="Your Telegram user ID"
          hint="A number, not your @name. Message @userinfobot in Telegram to see it. The bot answers only this account."
        >
          {(id, describedBy) => (
            <Input
              id={id}
              inputMode="numeric"
              value={owner}
              placeholder="123456789"
              autoComplete="off"
              aria-describedby={describedBy}
              onChange={(e) => void setMobileTelegramOwnerId(e.target.value)}
            />
          )}
        </Field>
        <SwitchRow
          title="Sign in from Telegram"
          detail="Pair a phone from a button in the bot's chat. Less private than the QR code: the one-time pairing key passes through Cloudflare or your server."
          checked={prefs.mobileTelegramSignIn}
          onChange={(value) => void setMobileTelegramSignIn(value)}
        />
        <TelegramActions
          status={status}
          configured={tokenSet === true && owner !== ""}
        />
      </section>
    </div>
  );
}
