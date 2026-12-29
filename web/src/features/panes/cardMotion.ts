type Rect = { left: number; top: number; width: number; height: number };
export type Rects = ReadonlyMap<number, Rect>;

const DURATION = 260;
const EASING = "cubic-bezier(0.22, 1, 0.36, 1)";

const right = (rect: Rect) => rect.left + rect.width;
const bottom = (rect: Rect) => rect.top + rect.height;
const same = (a: Rect, b: Rect) =>
  a.left === b.left &&
  a.top === b.top &&
  a.width === b.width &&
  a.height === b.height;

function overlap(a: Rect, b: Rect) {
  const width = Math.min(right(a), right(b)) - Math.max(a.left, b.left);
  const height = Math.min(bottom(a), bottom(b)) - Math.max(a.top, b.top);
  return width > 0 && height > 0 ? width * height : 0;
}

/**
 * Where each card comes from when one is added or closed. A new card comes in
 * from the side on which it stands beside the card that made room for it.
 */
export function cardOrigins(before: Rects, after: Rects): Rects {
  const from = new Map<number, Rect>();
  const kept = [...after.keys()].filter((id) => before.has(id));
  if (!kept.length || before.size === after.size) return from;
  for (const [id, rect] of after) {
    const old = before.get(id);
    if (old) {
      if (!same(old, rect)) from.set(id, old);
      continue;
    }
    let host: { was: Rect; now: Rect; area: number } | undefined;
    for (const other of kept) {
      const was = before.get(other) as Rect;
      const area = overlap(was, rect);
      if (area > (host?.area ?? 0))
        host = { was, now: after.get(other) as Rect, area };
    }
    if (!host) continue;
    const { was, now } = host;
    if (rect.left >= right(now)) from.set(id, { ...rect, left: right(was) });
    else if (right(rect) <= now.left)
      from.set(id, { ...rect, left: was.left - rect.width });
    else if (rect.top >= bottom(now))
      from.set(id, { ...rect, top: bottom(was) });
    else from.set(id, { ...rect, top: was.top - rect.height });
  }
  return from;
}

const inset = (rect: Rect) => ({
  left: `${rect.left}%`,
  top: `${rect.top}%`,
  right: `${100 - right(rect)}%`,
  bottom: `${100 - bottom(rect)}%`,
});

/**
 * Only the frames move. The terminals below have their final size from the
 * start, so none of them is laid out or drawn once more for this.
 */
export function moveCards(
  frames: Iterable<HTMLElement>,
  before: Rects,
  after: Rects,
): Animation[] {
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches)
    return [];
  const origins = cardOrigins(before, after);
  const running: Animation[] = [];
  if (!origins.size) return running;
  for (const frame of frames) {
    const id = Number(frame.dataset.name);
    const from = origins.get(id);
    const to = after.get(id);
    if (!from || !to) continue;
    const motion = frame.animate?.([inset(from), inset(to)], {
      duration: DURATION,
      easing: EASING,
    });
    if (motion) running.push(motion);
  }
  return running;
}
