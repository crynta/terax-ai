import { describe, expect, it, vi } from "vitest";

const invoke = vi.fn(() => Promise.resolve());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const {
  agentAskedLast,
  alertEvent,
  forgetAgentSignal,
  notifyPhone,
  recordAgentSignal,
} = await import("./push");

describe("agentAskedLast", () => {
  it("follows the last signal whether or not it was pushed", () => {
    recordAgentSignal(7, "attention");
    expect(agentAskedLast(7)).toBe(true);
    recordAgentSignal(7, "finished");
    expect(agentAskedLast(7)).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("forgets a pane", () => {
    recordAgentSignal(8, "attention");
    forgetAgentSignal(8);
    expect(agentAskedLast(8)).toBe(false);
  });

  it("pushing an alert does not change the signal", () => {
    notifyPhone({ kind: "attention", title: "t", leaf: 9, event: "e" });
    expect(invoke).toHaveBeenCalledOnce();
    expect(agentAskedLast(9)).toBe(false);
  });
});

describe("alertEvent", () => {
  it("names every transition apart, as a token Terax accepts", () => {
    const first = alertEvent(3, "attention");
    const second = alertEvent(3, "attention");
    expect(first).not.toBe(second);
    for (const id of [first, second, alertEvent(4_294_967_295, "finished")]) {
      expect(id).toMatch(/^[A-Za-z0-9_:.-]{1,64}$/);
    }
  });
});
