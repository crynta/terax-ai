import { describe, expect, it } from "vitest";
import { deviceActivity, pairingExpiry } from "./labels";
import { MOBILE_OFF, phoneConnected } from "./status";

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
