import { describe, expect, it } from "vitest";
import { getBuiltinTheme } from "@/modules/theme/themes/index";

// Herdr's palettes (src/settings.rs and defaults/themes, Apache-2.0) and the
// chrome it derives from them, so a port that drifts from Herdr fails here.
const HERDR = {
  graphite: {
    background: "#17191d",
    foreground: "#d2d4d9",
    selection: "#394454",
    ansi4: "#96b2d7",
  },
  ink: {
    background: "#111720",
    foreground: "#cdd6e4",
    selection: "#344861",
    ansi4: "#91b6ee",
  },
  moss: {
    background: "#151c19",
    foreground: "#cdd7ce",
    selection: "#354a40",
    ansi4: "#99b9cd",
  },
  "atom-one-dark": {
    background: "#21252b",
    foreground: "#abb2bf",
    selection: "#323844",
    ansi4: "#61afef",
  },
} as const;

function mix(a: string, b: string, t: number): string {
  const ch = (h: string, i: number) =>
    Number.parseInt(h.slice(1 + i * 2, 3 + i * 2), 16);
  return `#${[0, 1, 2]
    .map((i) =>
      Math.round(ch(a, i) * (1 - t) + ch(b, i) * t)
        .toString(16)
        .padStart(2, "0"),
    )
    .join("")}`;
}

describe("Herdr themes", () => {
  for (const [id, p] of Object.entries(HERDR)) {
    it(`${id} matches Herdr's palette and derived chrome`, () => {
      const theme = getBuiltinTheme(id);
      const dark = theme?.variants.dark;
      expect(dark).toBeDefined();
      const c = dark?.colors ?? {};
      const term = dark?.terminal ?? {};
      expect(c.background).toBe(p.background);
      expect(term.foreground).toBe(p.foreground);
      expect(term.selection).toBe(p.selection);
      expect(term.ansi?.[4]).toBe(p.ansi4);
      expect(term.ansi).toHaveLength(16);
      expect(c.sidebar).toBe(mix(p.background, "#000000", 0.32));
      expect(c.popover).toBe(mix(p.background, "#ffffff", 0.06));
      expect(c.secondary).toBe(mix(p.background, "#ffffff", 0.09));
      expect(c.mutedForeground).toBe(mix(p.background, "#eeeeef", 0.6));
      expect(c.ring).toBe(mix(p.background, "#eeeeef", 0.7));
      expect(c.sidebarPrimary).toBe(p.ansi4);
    });
  }
});
