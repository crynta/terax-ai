import { changedTerminalText } from "@shared/modules/terminal/ghostty/core/accessibleTerminalText";
import type { GhosttyTerminalModelApi } from "@shared/modules/terminal/ghostty/GhosttyTerminalModel";
import { subscribeWindowPresentation } from "@shared/modules/terminal/ghostty/windowPresentation";
import { createEffect, createSignal } from "solid-js";

export default function TerminalAccessibleOutput(props: {
  model: GhosttyTerminalModelApi;
  visible: boolean;
  focused: boolean;
  onExit: () => void;
}) {
  const [text, setText] = createSignal("");
  const [announcement, setAnnouncement] = createSignal("");
  createEffect(
    () => props.focused,
    (focused) => {
      if (!focused) setAnnouncement("");
    },
  );
  createEffect(
    () => (props.visible ? props.model : undefined),
    (model) => {
      if (!model) return;
      let timer: ReturnType<typeof setTimeout> | null = null;
      let presented = false;
      let disposed = false;
      let reading = false;
      let pending = false;
      let previous = "";
      const update = async () => {
        timer = null;
        if (!presented || disposed || model.isDisposed?.()) return;
        const start = model.viewportOriginLine();
        const end = start + Math.min(model.rows, 256) - 1;
        const cached = () => model.readTextRange?.(start, end) ?? "";
        reading = true;
        try {
          const value = model.selectionTextAsync
            ? await model
                .selectionTextAsync({
                  anchor: { line: start, column: 0 },
                  focus: { line: end, column: model.cols - 1 },
                  rectangular: false,
                })
                .catch(cached)
            : cached();
          if (!presented || disposed || model.isDisposed?.()) return;
          const next = value.slice(0, 64 * 1024);
          setText(next);
          setAnnouncement(
            props.focused ? changedTerminalText(previous, next) : "",
          );
          previous = next;
        } finally {
          reading = false;
          if (pending) {
            pending = false;
            schedule();
          }
        }
      };
      const schedule = () => {
        if (!presented || disposed) return;
        if (reading) pending = true;
        else if (timer === null) timer = setTimeout(() => void update(), 250);
      };
      const unlisten = subscribeWindowPresentation((state) => {
        presented = state.visible;
        if (presented) schedule();
        else if (timer !== null) {
          clearTimeout(timer);
          timer = null;
        }
      });
      const unsubscribe = model.subscribeDamage(schedule);
      return () => {
        disposed = true;
        unlisten();
        unsubscribe();
        if (timer !== null) clearTimeout(timer);
      };
    },
  );

  return (
    <>
      <pre
        role="document"
        tabindex={props.visible ? 0 : -1}
        aria-label="Terminal output. Page Up and Page Down browse history."
        class="sr-only focus:not-sr-only focus:absolute focus:inset-0 focus:z-20 focus:overflow-auto focus:bg-background focus:p-3 focus:text-foreground"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            props.onExit();
            return;
          }
          if (event.key === "PageUp" || event.key === "PageDown") {
            event.preventDefault();
            event.stopPropagation();
            props.model.scrollBy(
              (event.key === "PageUp" ? -1 : 1) * props.model.rows,
            );
          } else if (event.key === "End" && (event.ctrlKey || event.metaKey)) {
            event.preventDefault();
            props.model.scrollToBottom();
          }
        }}
      >
        {text()}
      </pre>
      <div
        class="sr-only"
        role="status"
        aria-live={props.visible && props.focused ? "polite" : "off"}
        aria-atomic="true"
      >
        {announcement()}
      </div>
    </>
  );
}
