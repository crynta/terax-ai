/** A pane counts as looked at once it has stayed in front this long. */
export const PANE_FOCUS_DWELL_MS = 2_500;

type Timer = ReturnType<typeof setTimeout>;

export interface PaneFocusReporter {
  /** The active terminal pane (or none) and whether the window is focused. */
  update(leafId: number | null, windowFocused: boolean): void;
  dispose(): void;
}

/**
 * Reports a pane to MenuTools when it comes forward: a tab or split switch,
 * or the window getting focus with it active. Cycling through tabs reports
 * nothing; the pane must stay in front for the dwell. Staying on one pane
 * reports it once, not again until it leaves and comes back.
 */
export function createPaneFocusReporter(
  report: (leafId: number) => void,
  dwellMs = PANE_FOCUS_DWELL_MS,
): PaneFocusReporter {
  let timer: Timer | null = null;
  let current: number | null = null;

  const cancel = (): void => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };

  return {
    update(leafId, windowFocused) {
      const next = windowFocused ? leafId : null;
      if (next === current) return;
      current = next;
      cancel();
      if (next === null) return;
      timer = setTimeout(() => {
        timer = null;
        report(next);
      }, dwellMs);
    },
    dispose: cancel,
  };
}
