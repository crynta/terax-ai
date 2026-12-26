/** The heading and two commits. */
export const MIN = 92;
/** The heading and six commits. */
export const NORMAL = 198;
/** What the files and the message keep, whatever else is open. */
export const WORK = 192;

/**
 * Where a drag of the upper edge ends: a height that fits, or folded when
 * less than half of the smallest height would be left.
 */
export const settle = (height: number, most: number) =>
  height < MIN / 2
    ? undefined
    : Math.round(Math.max(MIN, Math.min(height, Math.max(MIN, most))));
