import { describe, expect, it } from "vitest";
import {
  alertTroubleNotice,
  deviceActivity,
  expiredNotice,
  pairingExpiry,
} from "./labels";
import { alertWarning, MOBILE_OFF, phoneConnected } from "./status";

describe("phoneConnected", () => {
  it("treats a stopped server as disconnected", () => {
    expect(phoneConnected(MOBILE_OFF, Date.now())).toBe(false);
  });
});

describe("pairing labels", () => {
  const now = 10_000_000;

  it("shows a phone as connected while it is polling", () => {
    expect(deviceActivity(now - 2_000, now)).toBe("Connected");
    expect(deviceActivity(now + 5_000, now)).toBe("Connected");
    expect(deviceActivity(now - 30_000, now)).toBe("Active just now");
    expect(deviceActivity(now - 5 * 60_000, now)).toBe("Active 5 min ago");
    expect(deviceActivity(now - 3 * 3_600_000, now)).toBe("Active 3 h ago");
  });

  it("counts the pairing code down in whole minutes", () => {
    expect(pairingExpiry(now + 10 * 60_000, now)).toBe(
      "Works once, for one phone. Expires in 10 min.",
    );
    expect(pairingExpiry(now + 61_000, now)).toBe(
      "Works once, for one phone. Expires in 2 min.",
    );
    expect(pairingExpiry(now + 30_000, now)).toBe(
      "Works once, for one phone. Expires in under a minute.",
    );
  });
});

describe("expiredNotice", () => {
  it("names the phone, the reason and the way back", () => {
    const text = expiredNotice({
      label: "iPhone \u00b7 Safari",
      unreached: false,
    });
    expect(text).toContain("iPhone \u00b7 Safari");
    expect(text).toContain("24 hours");
    expect(text).toContain("new code");
    expect(text).not.toContain("could not send");
  });

  it("says when the phone could not be told", () => {
    expect(expiredNotice({ label: "Pixel", unreached: true })).toContain(
      "Terax could not send it the alert saying so.",
    );
  });

  it("is empty while phone access is off", () => {
    expect(MOBILE_OFF.expired).toEqual([]);
  });
});

describe("alertTroubleNotice", () => {
  const at = (ms: number) => `t${ms}`;

  it("tells how to turn alerts on again when the subscription is gone", () => {
    expect(
      alertTroubleNotice({ label: "Pixel", kind: "gone", sinceMs: 5 }, at),
    ).toBe(
      "Pixel stopped accepting alerts; open Terax on the phone to turn them on again.",
    );
  });

  it("says since when alerts failed, and that each was retried", () => {
    const failing = alertTroubleNotice(
      { label: "Pixel", kind: "failing", sinceMs: 5 },
      at,
    );
    expect(failing).toContain("have failed since t5");
    expect(failing).toContain("Each was retried for about ten minutes.");
    expect(failing).not.toContain("keeps trying");
    expect(MOBILE_OFF.alertTrouble).toEqual([]);
  });

  it("says when alerts could not be sent at all", () => {
    expect(
      alertTroubleNotice({ label: "Pixel", kind: "unsent", sinceMs: 5 }, at),
    ).toContain("could not set up sending");
  });
});

describe("alertWarning", () => {
  const running = { ...MOBILE_OFF, running: true };

  it("is quiet while alerts reach every phone, or phone access is off", () => {
    expect(alertWarning(MOBILE_OFF)).toBe(null);
    expect(alertWarning(running)).toBe(null);
    expect(
      alertWarning({
        ...running,
        expired: [{ label: "Pixel", atMs: 1, unreached: false }],
      }),
    ).toBe(null);
  });

  it("names any alert trouble, an unreached unpaired phone included", () => {
    expect(
      alertWarning({
        ...running,
        alertTrouble: [{ label: "Pixel", kind: "failing", sinceMs: 1 }],
      }),
    ).toBe("Phone access: alerts are not reaching a phone");
    expect(
      alertWarning({
        ...running,
        alertTrouble: [{ label: "Pixel", kind: "gone", sinceMs: 1 }],
        expired: [{ label: "iPhone", atMs: 1, unreached: true }],
      }),
    ).toBe("Phone access: alerts are not reaching 2 phones");
  });
});
