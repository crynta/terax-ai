import { describe, expect, it } from "vitest";
import { MIN_TERMINAL_GLASS, terminalGlassAlpha } from "../terminalGlass";
import type { Theme } from "../types";

const solid: Theme = { id: "solid", name: "Solid", variants: { dark: {} } };
const glass: Theme = { ...solid, id: "glass", vibrancy: { terminal: 0.35 } };

describe("terminalGlassAlpha", () => {
  it("is the theme's opacity only on macOS with the see-through frame on", () => {
    expect(terminalGlassAlpha(glass, true, true)).toBe(0.35);
    expect(terminalGlassAlpha(glass, false, true)).toBe(1);
    expect(terminalGlassAlpha(glass, true, false)).toBe(1);
  });

  it("stays opaque for themes without terminal glass", () => {
    expect(terminalGlassAlpha(solid, true, true)).toBe(1);
    expect(terminalGlassAlpha(undefined, true, true)).toBe(1);
  });

  it("clamps a value no theme validation would let through", () => {
    const thin: Theme = { ...solid, vibrancy: { terminal: 0.01 } };
    expect(terminalGlassAlpha(thin, true, true)).toBe(MIN_TERMINAL_GLASS);
    const broken: Theme = { ...solid, vibrancy: { terminal: Number.NaN } };
    expect(terminalGlassAlpha(broken, true, true)).toBe(1);
  });
});
