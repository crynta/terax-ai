import { cn } from "@shared/lib/utils";
import { Portal } from "@solidjs/web";
import {
  createEffect,
  createSignal,
  createUniqueId,
  type Element,
  Show,
} from "solid-js";

type Trigger = {
  id: string;
  open: () => boolean;
  toggle: (event: MouseEvent & { currentTarget: HTMLButtonElement }) => void;
};

export function ChromePopover(props: {
  label: string;
  side?: "top" | "bottom";
  align?: "start" | "end";
  menu?: boolean;
  class?: string;
  trigger: (trigger: Trigger) => Element;
  children: (close: () => void) => Element;
  onOpen?: () => void;
  initialFocus?: string;
  restoreFocus?: () => void;
}) {
  const id = createUniqueId();
  const [anchor, setAnchor] = createSignal<HTMLButtonElement>();
  let panel!: HTMLDivElement;

  const close = (restoreFocus = true) => {
    if (restoreFocus) {
      if (props.restoreFocus) props.restoreFocus();
      else anchor()?.focus();
    }
    setAnchor(undefined);
  };
  const toggle: Trigger["toggle"] = (event) => {
    if (anchor()) close();
    else {
      setAnchor(event.currentTarget);
      props.onOpen?.();
    }
  };

  createEffect(anchor, (trigger) => {
    if (!trigger) return;
    const content = panel;
    const position = () => {
      const rect = trigger.getBoundingClientRect();
      const side = props.side ?? "bottom";
      const above = side === "top";
      const height = above
        ? rect.top - 8
        : window.innerHeight - rect.bottom - 8;
      content.style.setProperty(
        "--chrome-popover-height",
        `${Math.max(0, height)}px`,
      );
      const width = content.offsetWidth;
      const x = props.align === "end" ? rect.right - width : rect.left;
      content.style.left = `${Math.max(4, Math.min(x, window.innerWidth - width - 4))}px`;
      if (above)
        content.style.bottom = `${window.innerHeight - rect.top + 4}px`;
      else content.style.top = `${rect.bottom + 8}px`;
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (
        target instanceof Node &&
        !trigger.contains(target) &&
        !content.contains(target)
      ) {
        close(false);
      }
    };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target;
      if (
        target instanceof Node &&
        !content.contains(target) &&
        target !== trigger
      )
        close(false);
    };
    const menuActions = () =>
      Array.from(
        content.querySelectorAll<HTMLButtonElement>(
          'button[role="menuitem"]:not(:disabled)',
        ),
      );
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (event.key === "Escape") {
        event.preventDefault();
        close();
      } else if (
        props.menu &&
        ["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)
      ) {
        const actions = menuActions();
        if (!actions.length) return;
        event.preventDefault();
        const focused = document.activeElement;
        const index =
          focused instanceof HTMLButtonElement ? actions.indexOf(focused) : -1;
        if (event.key === "Home" || (event.key === "ArrowDown" && index < 0))
          actions[0].focus();
        else if (event.key === "End" || index < 0) actions.at(-1)?.focus();
        else {
          const offset = event.key === "ArrowDown" ? 1 : -1;
          actions[(index + offset + actions.length) % actions.length].focus();
        }
      }
    };
    position();
    const initial = props.initialFocus
      ? content.querySelector<HTMLElement>(props.initialFocus)
      : undefined;
    (initial ?? (props.menu ? menuActions()[0] : undefined) ?? content).focus();
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("focusin", onFocusIn);
    content.addEventListener("keydown", onKeyDown);
    window.addEventListener("resize", position);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("focusin", onFocusIn);
      content.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("resize", position);
    };
  });

  return (
    <>
      {props.trigger({ id, open: () => !!anchor(), toggle })}
      <Show when={anchor()}>
        <Portal>
          {/* biome-ignore lint/a11y/useAriaPropsSupportedByRole: Both menu and dialog support an accessible name. */}
          <div
            id={id}
            ref={panel}
            role={props.menu ? "menu" : "dialog"}
            aria-label={props.label}
            tabindex="-1"
            class={cn(
              "fixed z-50 max-h-(--chrome-popover-height) max-w-[calc(100vw-8px)] overflow-auto rounded-md border bg-popover text-popover-foreground shadow-md outline-none animate-in fade-in-0 zoom-in-95 duration-150",
              props.class,
            )}
          >
            {props.children(close)}
          </div>
        </Portal>
      </Show>
    </>
  );
}
