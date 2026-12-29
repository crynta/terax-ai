import { describe, expect, it } from "vitest";
import { catppuccinMochaPalette } from "../cmThemes";

/** WCAG 2 relative luminance of an opaque `#rrggbb` colour. */
function luminance(hex: string): number {
  const value = Number.parseInt(hex.slice(1), 16);
  const channel = (raw: number) => {
    const c = raw / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return (
    0.2126 * channel((value >> 16) & 0xff) +
    0.7152 * channel((value >> 8) & 0xff) +
    0.0722 * channel(value & 0xff)
  );
}

function contrast(a: string, b: string): number {
  const [lighter, darker] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (lighter + 0.05) / (darker + 0.05);
}

describe("catppuccin mocha editor palette", () => {
  it("keeps comments at WCAG AA on the active line and the background", () => {
    const comment = catppuccinMochaPalette.comment;
    expect(
      contrast(comment, catppuccinMochaPalette.lineHighlight),
    ).toBeGreaterThanOrEqual(4.5);
    expect(contrast(comment, catppuccinMochaPalette.bg)).toBeGreaterThanOrEqual(
      4.5,
    );
  });
});
