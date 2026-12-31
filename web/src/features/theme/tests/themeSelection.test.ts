import { describe, expect, it } from "vitest";
import { themeSelectionPatch } from "../themeSelection";
import type { Theme } from "../types";

const solid: Theme = { id: "solid", name: "Solid", variants: { dark: {} } };
const glass: Theme = { ...solid, id: "glass", vibrancy: { sidebar: true } };

describe("themeSelectionPatch", () => {
  it("writes only the theme id for a theme without glass", () => {
    expect(themeSelectionPatch("solid", solid, false)).toEqual({
      themeId: "solid",
    });
  });

  it("switches the see-through frame on with a glass theme", () => {
    expect(themeSelectionPatch("glass", glass, false)).toEqual({
      themeId: "glass",
      windowVibrancy: true,
    });
  });

  it("leaves vibrancy alone when it is already on", () => {
    expect(themeSelectionPatch("glass", glass, true)).toEqual({
      themeId: "glass",
    });
  });

  it("writes only the id for an unknown theme", () => {
    expect(themeSelectionPatch("gone", undefined, false)).toEqual({
      themeId: "gone",
    });
  });
});
