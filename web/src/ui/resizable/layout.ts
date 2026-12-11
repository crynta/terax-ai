export type PanelLength = number | `${number}%` | `${number}px`;

export type Limits = {
  min: number;
  max: number;
  collapsed?: number;
};

export const EPSILON = 0.00001;

export function percentage(size: PanelLength, pixels: number): number {
  const value = Number.parseFloat(String(size));
  if (typeof size === "string" && size.endsWith("%")) return value;
  return pixels > 0 ? (value * 100) / pixels : 0;
}

function constrain(value: number, limits: Limits): number {
  const { min, max, collapsed } = limits;
  if (collapsed !== undefined && value < (collapsed + min) / 2)
    return collapsed;
  return Math.max(min, Math.min(max, value));
}

export function normalize(
  sizes: readonly number[],
  limits: readonly Limits[],
): number[] {
  const total = sizes.reduce((sum, size) => sum + size, 0);
  const next = sizes.map((size, index) =>
    constrain(total > 0 ? (size * 100) / total : size, limits[index]),
  );
  let remaining = 100 - next.reduce((sum, value) => sum + value, 0);
  for (const [index, size] of next.entries()) {
    // Keep explicitly collapsed panels collapsed when there is room elsewhere.
    if (size === limits[index].collapsed) continue;
    const adjusted = constrain(size + remaining, limits[index]);
    remaining -= adjusted - size;
    next[index] = adjusted;
    if (Math.abs(remaining) < EPSILON) break;
  }
  if (Math.abs(remaining) < EPSILON) return next;

  // Only search across collapse gaps when the continuous repair cannot fit.
  const ranges = limits.map(({ min, max, collapsed }, index) => {
    const open = { min, max };
    if (collapsed === undefined || collapsed === min) return [open];
    const closed = { min: collapsed, max: collapsed };
    return next[index] === collapsed ? [closed, open] : [open, closed];
  });
  const choices = ranges.map(([first]) => first);
  const minimum = limits.reduce(
    (sum, limit) => sum + (limit.collapsed ?? limit.min),
    0,
  );
  const maximum = limits.reduce((sum, limit) => sum + limit.max, 0);
  const gaps = ranges.flatMap((options, index) =>
    options.length > 1 ? [index] : [],
  );

  function choose(depth: number, lower: number, upper: number): boolean {
    if (lower > 100 + EPSILON || upper < 100 - EPSILON) return false;
    if (depth === gaps.length) return true;
    const index = gaps[depth];
    const { min, max, collapsed } = limits[index];
    for (const option of ranges[index]) {
      choices[index] = option;
      if (
        choose(
          depth + 1,
          lower + option.min - (collapsed ?? min),
          upper + option.max - max,
        )
      ) {
        return true;
      }
    }
    return false;
  }
  if (!choose(0, minimum, maximum)) return next;

  const fit = next.map((size, index) => constrain(size, choices[index]));
  remaining = 100 - fit.reduce((sum, size) => sum + size, 0);
  for (const [index, size] of fit.entries()) {
    fit[index] = constrain(size + remaining, choices[index]);
    remaining -= fit[index] - size;
    if (Math.abs(remaining) < EPSILON) break;
  }
  return fit;
}

function consume(
  sizes: readonly number[],
  limits: readonly Limits[],
  indices: readonly number[],
  delta: number,
  snapOutward: boolean,
): [number[], number] {
  const next = [...sizes];
  let remaining = delta;
  for (const index of indices) {
    if (Math.abs(remaining) < EPSILON) break;
    const size = sizes[index];
    const requested = size + remaining;
    const adjusted = constrain(requested, limits[index]);
    // A collapsible panel has a gap between its collapsed and minimum sizes.
    // Only the side that initiates a resize can request a jump across that gap.
    if (
      !snapOutward &&
      Math.abs(adjusted - size) > Math.abs(remaining) + EPSILON
    ) {
      const { min, collapsed } = limits[index];
      next[index] = remaining > 0 ? (collapsed ?? size) : min;
    } else {
      next[index] = adjusted;
    }
    remaining -= next[index] - size;
    if (remaining * delta <= 0) break;
  }
  return [next, delta - remaining];
}

export function transfer(
  sizes: readonly number[],
  limits: readonly Limits[],
  origin: readonly number[],
  destination: readonly number[],
  delta: number,
): readonly number[] {
  const [, requested] = consume(sizes, limits, origin, delta, true);
  let amount = requested;
  // Each retry drops a collapse/expand jump or exhausts the available capacity.
  for (
    let attempt = 0;
    attempt <= sizes.length && Math.abs(amount) >= EPSILON;
    attempt++
  ) {
    const [other, accepted] = consume(
      sizes,
      limits,
      destination,
      -amount,
      false,
    );
    const [next, applied] = consume(sizes, limits, origin, -accepted, false);
    if (Math.abs(applied + accepted) < EPSILON) {
      for (const index of destination) next[index] = other[index];
      return next;
    }
    amount = applied;
  }
  return sizes;
}

export function resizeDivider(
  sizes: readonly number[],
  limits: readonly Limits[],
  split: number,
  delta: number,
  keyboard = false,
): readonly number[] {
  if (Math.abs(delta) < EPSILON) return sizes;
  const before = sizes.slice(0, split).map((_, index) => split - index - 1);
  const after = sizes.slice(split).map((_, index) => split + index);
  const shrink = delta > 0 ? after : before;
  const grow = delta > 0 ? before : after;
  // Collapse a shrinking pane or expand a growing pane when the pointer
  // passes the midpoint between the collapsed and minimum sizes.
  const growLimits = limits[grow[0]];
  const shrinkLimits = limits[shrink[0]];
  const growingFromCollapsed = sizes[grow[0]] === growLimits.collapsed;
  let distance = Math.abs(delta);
  if (keyboard) {
    if (growingFromCollapsed)
      distance = Math.max(distance, growLimits.min - sizes[grow[0]]);
    if (
      shrinkLimits.collapsed !== undefined &&
      sizes[shrink[0]] === shrinkLimits.min
    ) {
      distance = Math.max(distance, shrinkLimits.min - shrinkLimits.collapsed);
    }
  }
  return growingFromCollapsed
    ? transfer(sizes, limits, grow, shrink, distance)
    : transfer(sizes, limits, shrink, grow, -distance);
}
