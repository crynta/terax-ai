import { describe, expect, it } from "vitest";
import { alertWarning, MOBILE_OFF, normalizeStatus } from "./status";

describe("normalizeStatus", () => {
  it("reads the full status native reports", () => {
    const raw = {
      ...MOBILE_OFF,
      running: true,
      tunnel: {
        state: "starting",
        publicUrl: "https://term.example.com",
        error: null,
        kind: "relay",
        detail: "Connecting to oracle",
      },
      telegram: {
        tokenSet: true,
        ownerSet: true,
        signIn: true,
        alertTrouble: { sinceMs: 5, error: "Bot was blocked by the user" },
      },
      alerts: { app: false, telegram: true },
    };
    expect(normalizeStatus(raw)).toEqual(raw);
  });

  it("fills fields an older build leaves out with the safe defaults", () => {
    const status = normalizeStatus({
      running: true,
      tunnel: { state: "ready", publicUrl: "https://a.b", error: null },
      pairing: null,
      lastClientMs: null,
    });
    expect(status.tunnel.kind).toBe("quick");
    expect(status.tunnel.detail).toBeNull();
    expect(status.telegram).toEqual(MOBILE_OFF.telegram);
    expect(status.alerts).toEqual({ app: true, telegram: false });
    expect(status.devices).toEqual([]);
    expect(status.expired).toEqual([]);
    expect(status.alertTrouble).toEqual([]);
  });

  it("drops malformed parts instead of passing them on", () => {
    const status = normalizeStatus({
      ...MOBILE_OFF,
      tunnel: { ...MOBILE_OFF.tunnel, kind: "tor", detail: 3 },
      telegram: { tokenSet: "yes", alertTrouble: { sinceMs: "now" } },
      alerts: [],
    });
    expect(status.tunnel.kind).toBe("quick");
    expect(status.tunnel.detail).toBeNull();
    expect(status.telegram).toEqual({
      tokenSet: false,
      ownerSet: false,
      signIn: false,
      alertTrouble: null,
    });
    expect(normalizeStatus(null)).toBe(MOBILE_OFF);
    expect(normalizeStatus({ running: true })).toBe(MOBILE_OFF);
  });
});

describe("alertWarning with Telegram", () => {
  const trouble = { sinceMs: 1, error: "timed out" };
  const running = { ...MOBILE_OFF, running: true };

  it("warns while Telegram alerts are on and failing", () => {
    expect(
      alertWarning({
        ...running,
        alerts: { app: true, telegram: true },
        telegram: { ...MOBILE_OFF.telegram, alertTrouble: trouble },
      }),
    ).toBe("Phone access: Telegram alerts are failing");
  });

  it("is quiet when the Telegram channel is off or phone access is", () => {
    const failing = {
      alerts: { app: true, telegram: false },
      telegram: { ...MOBILE_OFF.telegram, alertTrouble: trouble },
    };
    expect(alertWarning({ ...running, ...failing })).toBeNull();
    expect(
      alertWarning({
        ...MOBILE_OFF,
        ...failing,
        alerts: { app: true, telegram: true },
      }),
    ).toBeNull();
  });
});
