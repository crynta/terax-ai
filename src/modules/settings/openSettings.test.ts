import { describe, expect, it, vi } from "vitest";
import {
  openSettings,
  parseSettingsSection,
  registerSettingsOpener,
} from "./openSettings";

describe("parseSettingsSection", () => {
  it("accepts known sections", () => {
    expect(parseSettingsSection("themes")).toBe("themes");
  });

  it("maps legacy ids to models", () => {
    expect(parseSettingsSection("ai")).toBe("models");
    expect(parseSettingsSection("connections")).toBe("models");
  });

  it("rejects unknown or missing ids", () => {
    expect(parseSettingsSection("nope")).toBeNull();
    expect(parseSettingsSection(null)).toBeNull();
    expect(parseSettingsSection("")).toBeNull();
  });
});

describe("openSettings", () => {
  it("routes to the registered opener and stops after unregister", () => {
    const opener = vi.fn();
    const unregister = registerSettingsOpener(opener);
    openSettings("models");
    openSettings();
    expect(opener.mock.calls).toEqual([["models"], [undefined]]);
    unregister();
    openSettings("about");
    expect(opener).toHaveBeenCalledTimes(2);
  });

  it("a stale unregister does not remove a newer opener", () => {
    const first = vi.fn();
    const second = vi.fn();
    const unregisterFirst = registerSettingsOpener(first);
    const unregisterSecond = registerSettingsOpener(second);
    unregisterFirst();
    openSettings("fork");
    expect(second).toHaveBeenCalledWith("fork");
    expect(first).not.toHaveBeenCalled();
    unregisterSecond();
  });
});
