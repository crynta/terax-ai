import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { forgetMacRestForTests, macResting } from "./macRest";

beforeEach(() => {
  invoke.mockReset();
  forgetMacRestForTests();
});

describe("macResting", () => {
  it("asks once for a burst of alerts and again after a few seconds", async () => {
    invoke.mockResolvedValue(true);

    expect(await macResting(1_000)).toBe(true);
    expect(await macResting(5_999)).toBe(true);
    expect(invoke).toHaveBeenCalledOnce();
    expect(invoke).toHaveBeenCalledWith("mac_rest_active");

    invoke.mockResolvedValue(false);
    expect(await macResting(6_000)).toBe(false);
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("reads a failed check as not resting, so alerts are never lost to an error", async () => {
    invoke.mockRejectedValue(new Error("no backend"));

    expect(await macResting(1_000)).toBe(false);
  });
});
