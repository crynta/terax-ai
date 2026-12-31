/**
 * Opacity of the terminal background, shared by every pane of the window (they
 * share one theme and one canvas). 1 unless a glass theme is on over macOS
 * vibrancy (`terminalGlassAlpha`); at 1 the canvas stays `opaque` and every
 * pixel is drawn exactly as before.
 */
let current = 1;

export function terminalBackgroundAlpha(): number {
  return current;
}

/** True when the value changed. Anything outside (0, 1] means opaque. */
export function setTerminalBackgroundAlpha(alpha: number): boolean {
  const next = Number.isFinite(alpha) && alpha > 0 && alpha < 1 ? alpha : 1;
  if (next === current) return false;
  current = next;
  return true;
}

/** `opaque` lets WebKit skip blending the canvas layer; only glass needs alpha. */
export function canvasAlphaMode(alpha: number): GPUCanvasAlphaMode {
  return alpha < 1 ? "premultiplied" : "opaque";
}
