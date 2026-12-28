import { onCleanup } from "solid-js";

/** Timers that end with the scene. */
export function createTimers() {
  const timers = new Set<ReturnType<typeof setTimeout>>();
  const clear = () => {
    for (const timer of timers) clearTimeout(timer);
    timers.clear();
  };
  onCleanup(clear);
  return {
    clear,
    after(ms: number, run: () => void) {
      const timer = setTimeout(() => {
        timers.delete(timer);
        run();
      }, ms);
      timers.add(timer);
    },
  };
}
