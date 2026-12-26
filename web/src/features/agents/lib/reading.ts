import { commands } from "@/core/commands";
import type { Line } from "./attention";

const alone = /^(Shift|Control|Alt|Meta|CapsLock|Fn|Dead)$/;

/**
 * Reading is an act: typing, scrolling or clicking in the pane while it shows
 * the end of the answer. App shortcuts never get here.
 */
export function watchReading(from: {
  lines(): readonly Line[];
  leafId(): number | undefined;
  atEnd(): boolean;
}) {
  let frame = 0;
  const act = (event: Event) => {
    const leafId = from.leafId();
    if (
      frame ||
      leafId === undefined ||
      (event instanceof KeyboardEvent &&
        (alone.test(event.key) ||
          event.metaKey ||
          (event.ctrlKey && event.key === "Tab"))) ||
      !(event.target as Element).closest?.(
        `[data-active-panel="true"] [data-pane-leaf="${leafId}"]`,
      )
    )
      return;
    const drawn = from
      .lines()
      .filter(
        ({ group, target }) =>
          group === "new" && target.kind === "pane" && target.leafId === leafId,
      );
    if (!drawn.length) return;
    // A key or the wheel first brings the end into view.
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (from.leafId() !== leafId || !from.atEnd()) return;
      for (const { id, version } of drawn)
        void commands.attentionSeen(id, version).catch(console.error);
    });
  };
  const events = ["pointerdown", "wheel", "keydown"] as const;
  for (const name of events)
    document.addEventListener(name, act, { capture: true, passive: true });
  return () => {
    cancelAnimationFrame(frame);
    for (const name of events) document.removeEventListener(name, act, true);
  };
}
