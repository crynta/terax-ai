import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    entries = async () => [];
    get = async () => undefined;
    set = async () => undefined;
    save = async () => undefined;
    onChange = async () => () => undefined;
  },
  Store: class {},
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => undefined,
  listen: async () => () => undefined,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: async () => undefined }));
// Server rendering reads a zustand store's initial state, so the hook is replaced by a plain one.
const prefs = vi.hoisted(() => ({ value: {} as Record<string, unknown> }));
vi.mock("@/modules/settings/preferences", () => {
  const usePreferencesStore = (select?: (state: unknown) => unknown) =>
    select ? select(prefs.value) : prefs.value;
  usePreferencesStore.getState = () => prefs.value;
  usePreferencesStore.setState = (patch: Record<string, unknown>) => {
    prefs.value = { ...prefs.value, ...patch };
  };
  return { usePreferencesStore };
});

const { usePreferencesStore } = await import("@/modules/settings/preferences");
const { DEFAULT_PREFERENCES } = await import("@/modules/settings/store");
const { default: MobileAccessPanel } = await import("./MobileAccessPanel");
const { MobileAccessSettings } = await import("./MobileAccessSettings");
const { MOBILE_OFF } = await import("./lib/status");
type MobileStatus = import("./lib/status").MobileStatus;

function running(over: Partial<MobileStatus> = {}): MobileStatus {
  return {
    ...MOBILE_OFF,
    running: true,
    tunnel: { ...MOBILE_OFF.tunnel, state: "ready" },
    ...over,
  };
}

function panel(status: MobileStatus): string {
  return renderToString(
    createElement(MobileAccessPanel, { status, onStatus: () => {} }),
  );
}

function settings(
  props: Partial<Parameters<typeof MobileAccessSettings>[0]> = {},
): string {
  return renderToString(
    createElement(MobileAccessSettings, {
      status: MOBILE_OFF,
      tokenSet: false,
      onTokenSet: () => {},
      showAllErrors: false,
      restartNeeded: false,
      busy: false,
      onRestart: () => {},
      ...props,
    }),
  );
}

describe("MobileAccessPanel", () => {
  beforeEach(() => {
    usePreferencesStore.setState({ ...DEFAULT_PREFERENCES, hydrated: true });
  });

  it("shows the target, Turn on and every switch while off", () => {
    const html = panel(MOBILE_OFF);
    expect(html).toContain("Private Cloudflare link");
    expect(html).toContain("Turn on");
    expect(html).toContain("Settings");
    expect(html).toContain("App notifications");
    expect(html).toContain("Telegram notifications");
    expect(html).toContain("Share MenuTools data");
  });

  it("shows the tunnel's progress line while it starts", () => {
    const html = panel(
      running({
        tunnel: {
          ...MOBILE_OFF.tunnel,
          state: "starting",
          kind: "relay",
          detail: "Retrying in 8 s",
        },
      }),
    );
    expect(html).toContain("Preparing secure link");
    expect(html).toContain("Retrying in 8 s");
    expect(html).toContain("Turn off");
  });

  it("keeps paired phones, alert trouble and the link while ready", () => {
    const html = panel(
      running({
        tunnel: {
          ...MOBILE_OFF.tunnel,
          state: "ready",
          publicUrl: "https://a.trycloudflare.com",
        },
        devices: [{ id: "d", label: "Pixel", pairedMs: 0, lastSeenMs: 0 }],
        alertTrouble: [{ label: "Pixel", kind: "gone", sinceMs: 0 }],
        alerts: { app: true, telegram: true },
        telegram: {
          tokenSet: true,
          ownerSet: true,
          signIn: false,
          alertTrouble: { sinceMs: 0, error: "Bot was blocked by the user" },
        },
      }),
    );
    expect(html).toContain("Pixel");
    expect(html).toContain("Remove");
    expect(html).toContain("stopped accepting alerts");
    expect(html).toContain("Telegram alerts have failed since");
    expect(html).toContain("Bot was blocked by the user");
    expect(html).toContain("https://a.trycloudflare.com");
  });

  it("offers Retry now on a failed link, with when it retries and what pairing survives", () => {
    const failed = (kind: "quick" | "relay") =>
      panel(
        running({
          tunnel: {
            ...MOBILE_OFF.tunnel,
            state: "failed",
            kind,
            error: "ssh exited.",
            detail: "Retrying in 12 s",
          },
        }),
      );
    const quick = failed("quick");
    expect(quick).toContain("Retrying in 12 s");
    expect(quick).toContain("Retry now");
    expect(quick).not.toContain("Try again");
    expect(quick).toContain("phones pair again");
    expect(failed("relay")).toContain("paired phones stay paired");
  });

  it("never doubles a native message's full stop", () => {
    const html = panel(
      running({
        alerts: { app: true, telegram: true },
        telegram: {
          tokenSet: true,
          ownerSet: true,
          signIn: false,
          alertTrouble: { sinceMs: 0, error: "Bot was blocked." },
        },
      }),
    );
    expect(html).toContain("Bot was blocked<!-- -->. This clears");
    expect(html).not.toContain("blocked.");
  });

  it("names the relay error instead of the cloudflared install when ssh is missing", () => {
    const html = panel(
      running({
        tunnel: {
          ...MOBILE_OFF.tunnel,
          state: "missing",
          kind: "relay",
          error: "ssh was not found",
        },
      }),
    );
    expect(html).toContain("ssh was not found");
    expect(html).not.toContain("brew install cloudflared");
  });
});

describe("MobileAccessSettings", () => {
  beforeEach(() => {
    usePreferencesStore.setState({ ...DEFAULT_PREFERENCES, hydrated: true });
  });

  it("offers both connections and the Telegram setup", () => {
    const html = settings();
    expect(html).toContain("Cloudflare link");
    expect(html).toContain("Own server");
    expect(html).not.toContain("SSH host");
    expect(html).toContain("Bot token");
    expect(html).toContain("Not set");
    expect(html).toContain("Your Telegram user ID");
    expect(html).toContain("Sign in from Telegram");
    expect(html).toContain("Send sign-in link");
    expect(html).toContain("Send test message");
  });

  it("shows relay fields with every error after a failed start", () => {
    usePreferencesStore.setState({ mobileTransport: "relay" });
    const quiet = settings();
    expect(quiet).toContain("SSH host");
    expect(quiet).toContain("Remote port");
    expect(quiet).toContain("Public URL");
    expect(quiet).not.toContain('aria-invalid="true"');
    const loud = settings({ showAllErrors: true });
    expect(loud).toContain("Enter the server");
    expect(loud).toContain("Enter the address your server serves");
  });

  it("never shows a stored token, only that one is saved", () => {
    const html = settings({ tokenSet: true });
    expect(html).toContain("Saved in the Keychain");
    expect(html).toContain("Replace");
    expect(html).not.toContain('type="password"');
  });

  it("warns before applying a connection change that restarts phone access", () => {
    const html = settings({ restartNeeded: true, status: running() });
    expect(html).toContain("paired phones must scan a new code");
    expect(html).toContain("Apply and restart");
  });
});
