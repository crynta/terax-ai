import { beforeEach, describe, expect, it, vi } from "vitest";

// `store` is created at module load, so the plugin mock must be in place
// before `./store` is imported.
const state = vi.hoisted(() => ({
  entries: [] as [string, unknown][],
  written: new Map<string, unknown>(),
  emitted: [] as unknown[],
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    entries = async () => state.entries;
    get = async () => undefined;
    set = async (key: string, value: unknown) => {
      state.written.set(key, value);
    };
    save = async () => undefined;
    onChange = async () => () => undefined;
  },
  Store: class {},
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async (_event: string, payload: unknown) => {
    state.emitted.push(payload);
  },
  listen: async () => () => undefined,
}));

async function store(stored: [string, unknown][] = []) {
  state.entries = stored;
  vi.resetModules();
  return import("./store");
}

describe("phone access preferences", () => {
  beforeEach(() => {
    state.entries = [];
    state.written.clear();
    state.emitted = [];
  });

  it("default to a Cloudflare link, no Telegram sign-in, both alert channels", async () => {
    const { loadPreferences, DEFAULT_PREFERENCES } = await store();
    const prefs = await loadPreferences();
    const expected = {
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
    expect(prefs).toMatchObject(expected);
    expect(DEFAULT_PREFERENCES).toMatchObject(expected);
  });

  it("load what was stored", async () => {
    const { loadPreferences } = await store([
      ["mobileTransport", "relay"],
      ["mobileRelayHost", "oracle"],
      ["mobileRelaySshPort", 2222],
      ["mobileRelayRemotePort", 18030],
      ["mobileRelayPublicUrl", "https://term.example.com"],
      ["mobileTelegramOwnerId", "123456789"],
      ["mobileTelegramSignIn", true],
      ["mobileAlertsApp", false],
      ["mobileAlertsTelegram", false],
    ]);
    expect(await loadPreferences()).toMatchObject({
      mobileTransport: "relay",
      mobileRelayHost: "oracle",
      mobileRelaySshPort: 2222,
      mobileRelayRemotePort: 18030,
      mobileRelayPublicUrl: "https://term.example.com",
      mobileTelegramOwnerId: "123456789",
      mobileTelegramSignIn: true,
      mobileAlertsApp: false,
      mobileAlertsTelegram: false,
    });
  });

  it("replace stored values of the wrong shape", async () => {
    const { loadPreferences } = await store([
      ["mobileTransport", "tor"],
      ["mobileRelayHost", 7],
      ["mobileRelaySshPort", "22"],
      ["mobileRelayRemotePort", 1e6],
      ["mobileTelegramOwnerId", "@me"],
      ["mobileTelegramSignIn", "yes"],
      ["mobileAlertsApp", null],
    ]);
    expect(await loadPreferences()).toMatchObject({
      mobileTransport: "cloudflare",
      mobileRelayHost: "",
      mobileRelaySshPort: null,
      mobileRelayRemotePort: 18022,
      mobileTelegramOwnerId: "",
      mobileTelegramSignIn: false,
      mobileAlertsApp: true,
    });
  });

  it("write through the setters, coerced, and tell other windows", async () => {
    const s = await store();
    await s.setMobileTransport("relay");
    await s.setMobileRelayHost("  oracle ");
    await s.setMobileRelaySshPort(2222);
    await s.setMobileRelayRemotePort(0);
    await s.setMobileRelayPublicUrl("https://term.example.com ");
    await s.setMobileTelegramOwnerId("12 34a5");
    await s.setMobileTelegramSignIn(true);
    await s.setMobileAlertsApp(false);
    await s.setMobileAlertsTelegram(false);
    expect(Object.fromEntries(state.written)).toEqual({
      mobileTransport: "relay",
      mobileRelayHost: "oracle",
      mobileRelaySshPort: 2222,
      mobileRelayRemotePort: 0,
      mobileRelayPublicUrl: "https://term.example.com",
      mobileTelegramOwnerId: "12345",
      mobileTelegramSignIn: true,
      mobileAlertsApp: false,
      mobileAlertsTelegram: false,
    });
    expect(state.emitted).toHaveLength(9);
  });

  it("coerce ports and owner ids", async () => {
    const s = await store();
    expect(s.coerceMobileSshPort(null)).toBeNull();
    expect(s.coerceMobileSshPort(22.5)).toBeNull();
    expect(s.coerceMobileSshPort(65536)).toBeNull();
    expect(s.coerceMobileSshPort(0)).toBe(0);
    expect(s.coerceMobileRemotePort(-1)).toBe(18022);
    expect(s.coerceTelegramOwnerId(123456789)).toBe("123456789");
    expect(s.coerceTelegramOwnerId("1".repeat(20))).toBe("1".repeat(15));
    expect(s.coerceMobileText("x".repeat(600))).toHaveLength(512);
  });
});
