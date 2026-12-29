export function hasIntrinsicColor(rgba: Uint8ClampedArray): boolean {
  for (let offset = 0; offset < rgba.length; offset += 4) {
    if (rgba[offset + 3] < 16) continue;
    const red = rgba[offset];
    const green = rgba[offset + 1];
    const blue = rgba[offset + 2];
    if (
      Math.abs(red - green) > 8 ||
      Math.abs(red - blue) > 8 ||
      Math.abs(green - blue) > 8 ||
      Math.abs(255 - red) > 8
    ) {
      return true;
    }
  }
  return false;
}

/**
 * Pixels of a glyph drawn in white from the top left corner. With subpixel
 * smoothing (common on Linux) plain text has coloured edges and looks like an
 * emoji, so a coloured glyph is drawn once more in black: only text follows.
 */
export function readGlyph(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  draw: () => void,
): { rgba: Uint8ClampedArray; intrinsicColor: boolean } {
  const read = () => context.getImageData(0, 0, width, height).data;
  const rgba = read();
  if (!hasIntrinsicColor(rgba)) return { rgba, intrinsicColor: false };
  context.clearRect(0, 0, width, height);
  context.fillStyle = "black";
  draw();
  context.fillStyle = "white";
  if (!followsFill(rgba, read())) return { rgba, intrinsicColor: true };
  for (let i = 0; i < rgba.length; i += 4) {
    // One coverage for the pixel instead of one for each of its stripes.
    rgba[i + 3] = (rgba[i + 3] * (rgba[i] + rgba[i + 1] + rgba[i + 2])) / 765;
  }
  return { rgba, intrinsicColor: false };
}

function followsFill(white: Uint8ClampedArray, black: Uint8ClampedArray) {
  for (let i = 0; i < white.length; i += 4) {
    if (white[i + 3] < 64) continue;
    const light = Math.max(white[i], white[i + 1], white[i + 2]);
    const dark = Math.max(black[i], black[i + 1], black[i + 2]);
    if (light - dark < 128) return false;
  }
  return true;
}
