import { useTheme } from "@/features/theme/ThemeProvider";
import { closeToast, type ToastNotification, toastEntries } from "@/ui/toast";
import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import "./sonner.css";

export { toast } from "@/ui/toast";

type Position = `${"top" | "bottom"}-${"left" | "center" | "right"}`;

export interface ToasterProps {
  position?: Position;
  class?: string;
  duration?: number;
  style?: JSX.CSSProperties;
}

const GAP = 14;
const VISIBLE_TOASTS = 3;
/* Status artwork from Sonner.
MIT License

Copyright (c) 2023 Emil Kowalski

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/
const STATUS_PATHS = {
  success:
    "M10 18a8 8 0 1 0 0-16 8 8 0 0 0 0 16zm3.857-9.809a.75.75 0 0 0-1.214-.882l-3.483 4.79-1.88-1.88a.75.75 0 1 0-1.06 1.061l2.5 2.5a.75.75 0 0 0 1.137-.089z",
  info: "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0zm-7-4a1 1 0 1 1-2 0 1 1 0 0 1 2 0zM9 9a.75.75 0 0 0 0 1.5h.253a.25.25 0 0 1 .244.304l-.459 2.066A1.75 1.75 0 0 0 10.747 15H11a.75.75 0 0 0 0-1.5h-.253a.25.25 0 0 1-.244-.304l.459-2.066A1.75 1.75 0 0 0 9.253 9z",
  warning:
    "M9.401 3.003c1.155-2 4.043-2 5.197 0l7.355 12.748c1.154 2-.29 4.5-2.599 4.5H4.645c-2.309 0-3.752-2.5-2.598-4.5L9.4 3.003zM12 8.25a.75.75 0 0 1 .75.75v3.75a.75.75 0 0 1-1.5 0V9a.75.75 0 0 1 .75-.75zm0 8.25a.75.75 0 1 0 0-1.5.75.75 0 0 0 0 1.5z",
  error:
    "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0zm-8-5a.75.75 0 0 1 .75.75v4.5a.75.75 0 0 1-1.5 0v-4.5A.75.75 0 0 1 10 5zm0 10a1 1 0 1 0 0-2 1 1 0 0 0 0 2z",
};

function StatusIcon(props: { type: keyof typeof STATUS_PATHS }) {
  return (
    <svg
      viewBox={props.type === "warning" ? "0 0 24 24" : "0 0 20 20"}
      fill="currentColor"
      height="20"
      width="20"
      aria-hidden="true"
    >
      <path
        fill-rule="evenodd"
        clip-rule="evenodd"
        d={STATUS_PATHS[props.type]}
      />
    </svg>
  );
}

interface ToastItemProps {
  notification: ToastNotification;
  index: number;
  offset: number;
  expanded: boolean;
  paused: boolean;
  closing: boolean;
  duration?: number;
  position: Position;
  onHeight: (height: number | undefined) => void;
  onDragging: (dragging: boolean) => void;
}

function ToastItem(props: ToastItemProps) {
  let body!: HTMLDivElement;
  const [mounted, setMounted] = createSignal(false);
  const [swipe, setSwipe] = createSignal<
    { x: number; y: number } | undefined
  >();
  let pointer:
    | { id: number; x: number; y: number; start: number; axis?: "x" | "y" }
    | undefined;
  let current: ToastNotification | undefined;
  let remaining = 0;

  onSettled(() => {
    const frame = requestAnimationFrame(() => setMounted(true));
    const observer = new ResizeObserver(([entry]) => {
      // Keep fractional CSS pixels so offsets match the text's line heights.
      const height = entry.borderBoxSize?.[0]?.blockSize ?? body.offsetHeight;
      props.onHeight(height + 2);
    });
    observer.observe(body, { box: "border-box" });
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      props.onHeight(undefined);
      if (pointer) props.onDragging(false);
    };
  });

  createEffect(
    () => ({
      notification: props.notification,
      paused: props.paused,
      closing: props.closing,
      duration: props.duration,
    }),
    ({ notification, paused, closing, duration }) => {
      if (current !== notification) {
        current = notification;
        remaining = notification.duration ?? duration ?? 4000;
      }
      if (paused || closing || !Number.isFinite(remaining)) return;
      const start = performance.now();
      const timeout = setTimeout(
        () => closeToast(notification, "expire"),
        Math.max(0, remaining),
      );
      return () => {
        clearTimeout(timeout);
        remaining -= performance.now() - start;
      };
    },
  );

  const swipeDistance = (event: PointerEvent) => {
    const start = pointer;
    if (!start || start.id !== event.pointerId) return;
    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;
    if (!start.axis && Math.max(Math.abs(dx), Math.abs(dy)) >= 2) {
      start.axis = Math.abs(dx) > Math.abs(dy) ? "x" : "y";
    }
    const x = start.axis === "x" ? dx : 0;
    const y = start.axis === "y" ? dy : 0;
    const [vertical, horizontal] = props.position.split("-");
    const outside =
      start.axis === "x"
        ? horizontal === "center" || (horizontal === "right" ? x > 0 : x < 0)
        : vertical === "bottom"
          ? y > 0
          : y < 0;
    return { x, y, outside };
  };

  const endSwipe = (event: PointerEvent) => {
    const start = pointer;
    if (!start || start.id !== event.pointerId) return;
    const delta = swipeDistance(event);
    pointer = undefined;
    setSwipe(undefined);
    props.onDragging(false);
    if (event.type !== "pointerup" || !delta?.outside) return;
    const distance = Math.max(Math.abs(delta.x), Math.abs(delta.y));
    if (
      distance >= 45 ||
      distance / Math.max(1, performance.now() - start.start) > 0.11
    ) {
      closeToast(props.notification, "dismiss");
    }
  };

  const renderContent = (content: ToastNotification["title"]) =>
    typeof content === "function" ? content() : content;

  const button = (kind: "cancel" | "action") => (
    <Show when={props.notification[kind]}>
      {(action) => (
        <button
          type="button"
          data-toast-button={kind}
          onClick={(event) => {
            const notification = props.notification;
            action().onClick?.(event);
            if (kind === "cancel" || !event.defaultPrevented)
              closeToast(notification, "action");
          }}
        >
          {action().label}
        </button>
      )}
    </Show>
  );

  const type = () => props.notification.type;
  const icon = () => {
    const custom = props.notification.icon;
    const status = type();
    if (custom !== undefined) return custom;
    if (status !== "default") return <StatusIcon type={status} />;
  };

  return (
    <li
      class="terax-toast"
      tabindex={0}
      data-mounted={String(mounted())}
      data-closing={String(props.closing)}
      data-covered={String(!props.expanded && props.index > 0)}
      data-expanded={String(props.expanded)}
      data-visible={String(props.index < VISIBLE_TOASTS)}
      data-dragging={String(swipe() !== undefined)}
      aria-hidden={
        props.index >= VISIBLE_TOASTS || props.closing ? "true" : undefined
      }
      inert={props.index >= VISIBLE_TOASTS || props.closing}
      style={{
        "--toast-offset": `${props.expanded ? props.offset : props.index * GAP}px`,
        "--toast-scale": props.expanded ? 1 : 1 - props.index * 0.05,
        "--toast-order": -props.index,
        "--toast-swipe-x": `${swipe()?.x ?? 0}px`,
        "--toast-swipe-y": `${swipe()?.y ?? 0}px`,
      }}
      onPointerDown={(event) => {
        if (event.button !== 0 || (event.target as Element).closest("button"))
          return;
        pointer = {
          id: event.pointerId,
          x: event.clientX,
          y: event.clientY,
          start: performance.now(),
        };
        props.onDragging(true);
        event.currentTarget.setPointerCapture?.(event.pointerId);
      }}
      onPointerMove={(event) => {
        const delta = swipeDistance(event);
        if (!delta || !pointer?.axis) return;
        const dampen = (value: number) => value / (1.5 + Math.abs(value) / 20);
        setSwipe(
          delta.outside ? delta : { x: dampen(delta.x), y: dampen(delta.y) },
        );
      }}
      onPointerUp={endSwipe}
      onPointerCancel={endSwipe}
      onLostPointerCapture={endSwipe}
    >
      <div class="terax-toast-body" ref={body}>
        <Show when={icon()}>
          {(node) => <span class="terax-toast-icon">{node()}</span>}
        </Show>
        <div class="terax-toast-copy">
          <div class="terax-toast-title">
            {renderContent(props.notification.title)}
          </div>
          <Show when={props.notification.description}>
            {(description) => (
              <div class="terax-toast-description">
                {renderContent(description())}
              </div>
            )}
          </Show>
        </div>
        {button("cancel")}
        {button("action")}
      </div>
    </li>
  );
}

export function Toaster(props: ToasterProps) {
  const theme = useTheme();
  const [expanded, setExpanded] = createSignal(false);
  const [dragging, setDragging] = createSignal(false);
  const [hidden, setHidden] = createSignal(false);
  const [heights, setHeights] = createSignal<
    ReadonlyMap<string | number, number>
  >(new Map());
  const entries = toastEntries;
  const active = createMemo(() => entries().filter((entry) => !entry.closing));
  const position = () => props.position ?? "bottom-right";
  let list!: HTMLOListElement;
  let restoreFocus: HTMLElement | undefined;

  onSettled(() => {
    const handleVisibility = () => setHidden(document.hidden);
    const handleKey = (event: KeyboardEvent) => {
      if (event.altKey && event.code === "KeyT" && active().length) {
        setExpanded(true);
        if (
          document.activeElement instanceof HTMLElement &&
          !list.contains(document.activeElement)
        ) {
          restoreFocus = document.activeElement;
        }
        list.focus();
      }
      if (event.code === "Escape" && list.contains(document.activeElement)) {
        setExpanded(false);
        restoreFocus?.focus({ preventScroll: true });
        restoreFocus = undefined;
      }
    };
    document.addEventListener("visibilitychange", handleVisibility);
    document.addEventListener("keydown", handleKey);
    handleVisibility();
    return () => {
      document.removeEventListener("visibilitychange", handleVisibility);
      document.removeEventListener("keydown", handleKey);
      restoreFocus?.focus({ preventScroll: true });
    };
  });

  createEffect(
    () => active().length,
    (length) => {
      if (length === 0) {
        setExpanded(false);
        restoreFocus?.focus({ preventScroll: true });
        restoreFocus = undefined;
      }
    },
  );

  return (
    <section
      aria-label="Notifications alt+T"
      aria-live="polite"
      aria-relevant="additions text"
      aria-atomic="false"
    >
      <ol
        ref={list}
        tabindex={-1}
        class={["terax-toaster", "toaster group", props.class]}
        data-y={position().split("-")[0]}
        data-x={position().split("-")[1]}
        data-theme={theme.resolvedMode}
        style={{
          "--normal-bg": "var(--popover)",
          "--normal-text": "var(--popover-foreground)",
          "--normal-border": "var(--border)",
          "--border-radius": "var(--radius)",
          "--toast-front-height": `${heights().get(active()[0]?.notification.id) ?? 0}px`,
          ...props.style,
        }}
        onMouseEnter={() => setExpanded(true)}
        onMouseMove={() => setExpanded(true)}
        onMouseLeave={() => {
          if (!dragging() && !list.contains(document.activeElement))
            setExpanded(false);
        }}
        onFocusIn={() => setExpanded(true)}
        onFocusOut={(event) => {
          if (
            event.relatedTarget instanceof Node &&
            list.contains(event.relatedTarget)
          )
            return;
          setExpanded(false);
          restoreFocus = undefined;
        }}
      >
        <For each={entries()} keyed={(entry) => entry.notification.id}>
          {(entry, index) => {
            const id = untrack(() => entry().notification.id);
            const stack = createMemo(
              (previous: { index: number; offset: number } | undefined) => {
                if (entry().closing && previous) return previous;
                let offset = 0;
                const stack = active();
                const indexInStack = stack.findIndex(
                  (item) => item.notification.id === id,
                );
                for (const item of stack.slice(0, Math.max(0, indexInStack))) {
                  offset += GAP + (heights().get(item.notification.id) ?? 0);
                }
                return {
                  index: indexInStack < 0 ? index() : indexInStack,
                  offset,
                };
              },
            );
            return (
              <ToastItem
                notification={entry().notification}
                index={stack().index}
                offset={stack().offset}
                expanded={expanded()}
                paused={expanded() || dragging() || hidden()}
                closing={entry().closing}
                duration={props.duration}
                position={position()}
                onHeight={(height) =>
                  setHeights((previous) => {
                    if (previous.get(id) === height) return previous;
                    const next = new Map(previous);
                    if (height === undefined) next.delete(id);
                    else next.set(id, height);
                    return next;
                  })
                }
                onDragging={setDragging}
              />
            );
          }}
        </For>
      </ol>
    </section>
  );
}
