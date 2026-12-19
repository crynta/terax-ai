import { describe, expect, it } from "vitest";
import {
  connectionChanged,
  describeTarget,
  type MobilePrefs,
  mobileStartArgs,
  normalizePublicUrl,
  panelSubtitle,
  relayErrors,
  startKey,
  statusTone,
  telegramGap,
  tunnelProgress,
} from "./config";
import { alertChannelArgs, telegramArgs } from "./nativePrefs";
import { MOBILE_OFF, type MobileStatus } from "./status";

const PREFS: MobilePrefs = {
  mobileTransport: "cloudflare",
  mobileRelayHost: "",
  mobileRelaySshPort: null,
  mobileRelayRemotePort: 18022,
  mobileRelayPublicUrl: "",
  mobileTelegramOwnerId: "",
  mobileTelegramSignIn: false,
  mobileAlertsApp: true,
  mobileAlertsTelegram: true,
};

const RELAY: MobilePrefs = {
  ...PREFS,
  mobileTransport: "relay",
  mobileRelayHost: "oracle",
  mobileRelayPublicUrl: "https://term.example.com/",
};

function running(over: Partial<MobileStatus["tunnel"]> = {}): MobileStatus {
  return {
    ...MOBILE_OFF,
    running: true,
    tunnel: { ...MOBILE_OFF.tunnel, state: "ready", ...over },
  };
}

describe("normalizePublicUrl", () => {
  it("keeps a bare https origin and drops trailing slashes", () => {
    expect(normalizePublicUrl("https://term.example.com")).toBe(
      "https://term.example.com",
    );
    expect(normalizePublicUrl(" https://term.example.com:8443/// ")).toBe(
      "https://term.example.com:8443",
    );
  });

  it("refuses anything but an https origin", () => {
    for (const url of [
      "",
      "http://term.example.com",
      "https://",
      "https:///",
      "https://term.example.com/path",
      "https://term.example.com?x=1",
      "https://term.example.com#k=1",
      "https://term example.com",
      "https://.example.com",
      "https://-example.com",
      "https://term.example.com:0",
      "https://term.example.com:70000",
      "https://user@term.example.com",
      `https://${"a".repeat(2048)}.com`,
    ]) {
      expect(normalizePublicUrl(url), url).toBeNull();
    }
  });
});

describe("relayErrors", () => {
  it("passes a complete relay", () => {
    expect(relayErrors(RELAY)).toEqual({});
    expect(
      relayErrors({
        ...RELAY,
        mobileRelayHost: "ubuntu@1.2.3.4",
        mobileRelaySshPort: 2222,
        mobileRelayRemotePort: 65535,
      }),
    ).toEqual({});
  });

  it("names each wrong field", () => {
    const errors = relayErrors({
      ...RELAY,
      mobileRelayHost: "-oProxyCommand=x",
      mobileRelaySshPort: 0,
      mobileRelayRemotePort: 1023,
      mobileRelayPublicUrl: "http://x.dev",
    });
    expect(Object.keys(errors).sort()).toEqual([
      "host",
      "publicUrl",
      "remotePort",
      "sshPort",
    ]);
  });

  it("refuses hosts that could carry options or shell syntax", () => {
    for (const host of ["", "a b", "a;b", "a$(b)", "a/b", "host:22", "-"]) {
      expect(
        relayErrors({ ...RELAY, mobileRelayHost: host }).host,
        host,
      ).toBeDefined();
    }
    expect(
      relayErrors({ ...RELAY, mobileRelayHost: "a".repeat(254) }).host,
    ).toBeDefined();
    expect(
      relayErrors({ ...RELAY, mobileRelayHost: "a".repeat(253) }).host,
    ).toBeUndefined();
  });

  it("asks for a missing field differently from a malformed one", () => {
    const empty = relayErrors({ ...RELAY, mobileRelayPublicUrl: "" });
    const bad = relayErrors({ ...RELAY, mobileRelayPublicUrl: "term.dev" });
    expect(empty.publicUrl).toMatch(/Enter/);
    expect(bad.publicUrl).toMatch(/without a path/);
  });
});

describe("mobileStartArgs", () => {
  it("starts Cloudflare without a relay, whatever the relay fields hold", () => {
    expect(mobileStartArgs({ ...PREFS, mobileRelayHost: "bad host" })).toEqual({
      ok: true,
      args: { config: { transport: "cloudflare", relay: null } },
    });
  });

  it("starts a valid relay with a normalized origin", () => {
    expect(mobileStartArgs({ ...RELAY, mobileRelaySshPort: 2222 })).toEqual({
      ok: true,
      args: {
        config: {
          transport: "relay",
          relay: {
            host: "oracle",
            sshPort: 2222,
            remotePort: 18022,
            publicUrl: "https://term.example.com",
          },
        },
      },
    });
  });

  it("refuses an invalid relay with its errors", () => {
    const result = mobileStartArgs({ ...RELAY, mobileRelayHost: "" });
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.errors.host).toBeDefined();
  });
});

describe("native preference arguments", () => {
  it("reports the owner only when it is a Telegram id", () => {
    expect(telegramArgs(PREFS)).toEqual({ ownerId: null, signIn: false });
    expect(
      telegramArgs({
        mobileTelegramOwnerId: "123456789",
        mobileTelegramSignIn: true,
      }),
    ).toEqual({ ownerId: "123456789", signIn: true });
    expect(
      telegramArgs({
        mobileTelegramOwnerId: "1".repeat(16),
        mobileTelegramSignIn: true,
      }).ownerId,
    ).toBeNull();
  });

  it("reports both alert channels as set", () => {
    expect(alertChannelArgs(PREFS)).toEqual({ app: true, telegram: true });
    expect(
      alertChannelArgs({ mobileAlertsApp: false, mobileAlertsTelegram: false }),
    ).toEqual({ app: false, telegram: false });
  });
});

describe("telegramGap", () => {
  const wanted = { ...PREFS, mobileTelegramSignIn: true };

  it("says nothing while Telegram is unused or the token is unknown", () => {
    expect(
      telegramGap({ ...PREFS, mobileAlertsTelegram: false }, false),
    ).toBeNull();
    expect(telegramGap(wanted, null)).toBeNull();
  });

  it("names what is missing", () => {
    expect(telegramGap(wanted, false)).toMatch(/bot token and your/);
    expect(
      telegramGap({ ...wanted, mobileTelegramOwnerId: "42" }, false),
    ).toMatch(/^Add a bot token/);
    expect(telegramGap(wanted, true)).toMatch(/user ID/);
    expect(
      telegramGap({ ...wanted, mobileTelegramOwnerId: "42" }, true),
    ).toBeNull();
  });
});

describe("connectionChanged", () => {
  const cloudflare = mobileStartArgs(PREFS);
  const relay = mobileStartArgs(RELAY);
  if (!cloudflare.ok || !relay.ok) throw new Error("fixtures must be valid");

  it("is false while phone access is off", () => {
    expect(connectionChanged(MOBILE_OFF, relay.args, null)).toBe(false);
  });

  it("compares with the connection this window started", () => {
    const status = running();
    const key = startKey(cloudflare.args);
    expect(connectionChanged(status, cloudflare.args, key)).toBe(false);
    expect(connectionChanged(status, relay.args, key)).toBe(true);
    const moved = mobileStartArgs({ ...RELAY, mobileRelayRemotePort: 18023 });
    if (!moved.ok) throw new Error("valid");
    expect(connectionChanged(status, moved.args, startKey(relay.args))).toBe(
      true,
    );
  });

  it("falls back to the tunnel's kind and address after a reload", () => {
    expect(connectionChanged(running(), cloudflare.args, null)).toBe(false);
    expect(connectionChanged(running(), relay.args, null)).toBe(true);
    const onRelay = running({
      kind: "relay",
      publicUrl: "https://term.example.com",
    });
    expect(connectionChanged(onRelay, relay.args, null)).toBe(false);
    expect(connectionChanged(onRelay, cloudflare.args, null)).toBe(true);
    expect(
      connectionChanged(
        { ...onRelay, tunnel: { ...onRelay.tunnel, publicUrl: "https://a.b" } },
        relay.args,
        null,
      ),
    ).toBe(true);
  });
});

describe("panel wording", () => {
  it("describes the target while off", () => {
    expect(describeTarget(PREFS)).toBe("Private Cloudflare link");
    expect(describeTarget(RELAY)).toBe("Own server, term.example.com");
    expect(describeTarget({ ...RELAY, mobileRelayHost: "" })).toBe(
      "Own server, not set up yet",
    );
    expect(panelSubtitle(MOBILE_OFF, RELAY, false)).toBe(
      "Own server, term.example.com",
    );
  });

  it("follows the link and its phones while on", () => {
    expect(panelSubtitle(running(), PREFS, true)).toBe("Phone connected");
    const pairing = { link: "x", qrSvg: null, expiresMs: 0 };
    expect(panelSubtitle({ ...running(), pairing }, PREFS, false)).toMatch(
      /^Scan the code with/,
    );
    expect(
      panelSubtitle(
        {
          ...running(),
          pairing,
          telegram: { ...MOBILE_OFF.telegram, signIn: true },
        },
        PREFS,
        false,
      ),
    ).toMatch(/Telegram/);
    expect(panelSubtitle(running({ state: "starting" }), PREFS, false)).toBe(
      "Preparing secure link",
    );
    expect(panelSubtitle(running({ state: "failed" }), PREFS, false)).toBe(
      "Link unavailable",
    );
  });

  it("shows the tunnel's own progress while it starts", () => {
    expect(
      tunnelProgress(running({ state: "starting", detail: "Retrying in 8 s" })),
    ).toBe("Retrying in 8 s");
    expect(tunnelProgress(running({ state: "starting", kind: "relay" }))).toBe(
      "Connecting to your server",
    );
    expect(tunnelProgress(running({ state: "starting" }))).toBe(
      "Creating tunnel",
    );
  });

  it("colours the dot by state", () => {
    expect(statusTone(MOBILE_OFF)).toBe("off");
    expect(statusTone(running())).toBe("ready");
    expect(statusTone(running({ state: "starting" }))).toBe("busy");
    expect(statusTone(running({ state: "missing" }))).toBe("failed");
  });
});
