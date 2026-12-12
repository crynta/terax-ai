import type { SHADE_MEDIUM, fillBlock, fillFractions } from "./blockElements";
import type {
  LINE_HEAVY,
  LINE_LIGHT,
  diagonalUpperLeftToLowerRight,
  diagonalUpperRightToLowerLeft,
  drawLines,
} from "./boxDrawing";
import type { signedArea } from "./SpriteMask";

/** The eager drawing helpers the lazily loaded code builds on (`legacyComputing.ts`). */
export type BuiltinTools = {
  readonly SHADE_MEDIUM: typeof SHADE_MEDIUM;
  readonly LINE_HEAVY: typeof LINE_HEAVY;
  readonly LINE_LIGHT: typeof LINE_LIGHT;
  readonly fillBlock: typeof fillBlock;
  readonly fillFractions: typeof fillFractions;
  readonly drawLines: typeof drawLines;
  readonly diagonalUpperLeftToLowerRight: typeof diagonalUpperLeftToLowerRight;
  readonly diagonalUpperRightToLowerLeft: typeof diagonalUpperRightToLowerLeft;
  readonly signedArea: typeof signedArea;
};
