export const SYNCHRONIZED_OUTPUT_PRESENTATION_WATCHDOG_MS = 1_000;

/**
 * Prevents a renderer frame from observing a partially-updated DEC synchronized
 * output transaction. A bounded watchdog keeps a broken application from
 * freezing the last complete frame indefinitely. `observe` receives the mode
 * level after every write, so an expired transaction stays over until the mode
 * is seen off: an application that died inside one would otherwise re-arm the
 * hold on its next write and update the screen once a second. Parser reset
 * events also observe the off state when a write immediately enables it again.
 */
export class SynchronizedOutputPresentationGate {
  private watchdog: ReturnType<typeof setTimeout> | null = null;
  private active = false;

  constructor(private readonly release: () => void) {}

  get suppressed(): boolean {
    return this.watchdog !== null;
  }

  observe(active: boolean): void {
    if (active === this.active) return;
    this.active = active;
    if (active) {
      this.watchdog = setTimeout(() => {
        this.watchdog = null;
        this.release();
      }, SYNCHRONIZED_OUTPUT_PRESENTATION_WATCHDOG_MS);
    } else if (this.suppressed) {
      this.dispose();
      this.release();
    }
  }

  dispose(): void {
    if (this.watchdog !== null) clearTimeout(this.watchdog);
    this.watchdog = null;
    this.active = false;
  }
}
