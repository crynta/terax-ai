import { afterEach, describe, expect, it } from "vitest";
import {
  canvasAlphaMode,
  setTerminalBackgroundAlpha,
  terminalBackgroundAlpha,
} from "../../../ghostty/gpu/backgroundAlpha";

afterEach(() => {
  setTerminalBackgroundAlpha(1);
});

describe("terminal background alpha", () => {
  it("starts opaque and reports only real changes", () => {
    expect(terminalBackgroundAlpha()).toBe(1);
    expect(setTerminalBackgroundAlpha(0.35)).toBe(true);
    expect(setTerminalBackgroundAlpha(0.35)).toBe(false);
    expect(terminalBackgroundAlpha()).toBe(0.35);
  });

  it("treats anything outside (0, 1) as opaque", () => {
    for (const bad of [0, -1, 1, 2, Number.NaN, Number.POSITIVE_INFINITY]) {
      setTerminalBackgroundAlpha(0.5);
      setTerminalBackgroundAlpha(bad);
      expect(terminalBackgroundAlpha()).toBe(1);
    }
  });

  it("keeps the canvas opaque unless the terminal is translucent", () => {
    expect(canvasAlphaMode(1)).toBe("opaque");
    expect(canvasAlphaMode(0.35)).toBe("premultiplied");
  });
});
