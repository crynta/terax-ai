import type { Theme } from "./types";

/** Below this the terminal text loses its surface against a busy desktop. */
export const MIN_TERMINAL_GLASS = 0.2;

/**
 * Opacity of the terminal background. Only a theme that asks for it
 * (`vibrancy.terminal`), with the see-through frame on and on macOS, gets less
 * than 1: anywhere else the window behind is opaque and a translucent terminal
 * would only mix with it. 1 keeps the canvas opaque, as every other theme draws.
 */
export function terminalGlassAlpha(
  theme: Theme | undefined,
  vibrancyOn: boolean,
  mac: boolean,
): number {
  const alpha = theme?.vibrancy?.terminal;
  if (!mac || !vibrancyOn || typeof alpha !== "number") return 1;
  if (!Number.isFinite(alpha)) return 1;
  return Math.min(1, Math.max(MIN_TERMINAL_GLASS, alpha));
}
