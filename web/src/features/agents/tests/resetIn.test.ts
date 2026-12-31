import { describe, expect, it } from "vitest";
import { resetIn } from "../lib/usage";

describe("resetIn", () => {
  const now = Date.UTC(2026, 0, 1);
  it("says the largest whole unit left", () => {
    expect(resetIn(now + 30e3, now)).toBe("in 1 minute");
    expect(resetIn(now + 25 * 6e4, now)).toBe("in 25 minutes");
    expect(resetIn(now + 3 * 36e5, now)).toBe("in 3 hours");
    expect(resetIn(now + 47 * 36e5, now)).toBe("in 47 hours");
    expect(resetIn(now + 5 * 864e5, now)).toBe("in 5 days");
    expect(resetIn(now + 864e5 * 1.2 + 48 * 36e5, now)).toBe("in 3 days");
  });
});
