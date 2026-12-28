import { menuPresence } from "@/ui/menu-presence";
import {
  createEffect,
  createSignal,
  createUniqueId,
  type Element,
  Loading,
  lazy,
  onCleanup,
  Show,
} from "solid-js";

export type MenuAnchor = {
  initialFocus?: "first" | "last";
} & (
  | {
      trigger: HTMLElement;
      x?: never;
      y?: never;
      side?: "top" | "bottom";
      align?: "start" | "center" | "end";
      sideOffset?: number;
      alignOffset?: number;
    }
  | { x: number; y: number; trigger?: HTMLElement }
);

type MenuPopupProps = {
  anchor?: MenuAnchor;
  id?: string;
  label?: string;
  class?: string;
  onClose(): void;
  onExit?: () => void;
  restoreFocus?: () => void;
  children: (
    close: (focus?: boolean) => void,
    anchor: () => MenuAnchor,
  ) => Element;
};

const Surface = lazy(() => import("@/ui/menu-surface"), {
  export: "MenuSurface",
});

export function consumeMenuEvent(event: Event) {
  event.preventDefault();
  event.stopImmediatePropagation();
}

function preventDismissalClick() {
  const options = { capture: true } as const;
  const stop = (event: Event) => {
    consumeMenuEvent(event);
    clear();
  };
  const clear = () => {
    document.removeEventListener("click", stop, options);
    document.removeEventListener("auxclick", stop, options);
    document.removeEventListener("contextmenu", stop, options);
    document.removeEventListener("pointerdown", clear, options);
    document.removeEventListener("pointercancel", clear, options);
    clearTimeout(timeout);
  };
  const timeout = setTimeout(clear, 1000);
  document.addEventListener("click", stop, options);
  document.addEventListener("auxclick", stop, options);
  document.addEventListener("contextmenu", stop, options);
  document.addEventListener("pointerdown", clear, options);
  document.addEventListener("pointercancel", clear, options);
}

export function MenuPopup(props: MenuPopupProps) {
  const [present, finish] = menuPresence(() => props.anchor);
  let layer: HTMLDivElement | undefined;
  let enabled = false;
  let returnTo: HTMLElement | undefined;
  let restore: (() => void) | undefined;

  const restoreFocus = () => {
    if (restore) restore();
    else if (returnTo?.isConnected) returnTo.focus({ preventScroll: true });
  };
  const close = (focus = true) => {
    if (!enabled) return;
    enabled = false;
    if (focus) restoreFocus();
    props.onClose();
  };

  createEffect(
    () => ({
      anchor: props.anchor,
      restoreFocus: props.restoreFocus,
    }),
    ({ anchor, restoreFocus }) => {
      if (!anchor) return;
      const active = document.activeElement;
      returnTo =
        anchor.trigger ?? (active instanceof HTMLElement ? active : undefined);
      restore = restoreFocus;
      enabled = true;

      const inside = (event: Event) =>
        event.target instanceof window.Element &&
        layer?.contains(event.target) &&
        !!event.target.closest("[data-menu-panel]");
      const pointerDown = (event: PointerEvent) => {
        if (!enabled || inside(event)) return;
        consumeMenuEvent(event);
        preventDismissalClick();
        close();
      };
      const scroll = (event: Event) => {
        if (enabled && !inside(event)) {
          if (event.cancelable) event.preventDefault();
          close();
        }
      };
      const focus = (event: FocusEvent) => {
        // A newly opened dialog can take focus while the menu is active.
        if (enabled && !inside(event)) close(false);
      };
      const blur = () => close(false);

      document.addEventListener("pointerdown", pointerDown, true);
      document.addEventListener("focusin", focus, true);
      document.addEventListener("scroll", scroll, true);
      window.addEventListener("wheel", scroll, {
        capture: true,
        passive: false,
      });
      window.addEventListener("blur", blur);
      return () => {
        enabled = false;
        document.removeEventListener("pointerdown", pointerDown, true);
        document.removeEventListener("focusin", focus, true);
        document.removeEventListener("scroll", scroll, true);
        window.removeEventListener("wheel", scroll, true);
        window.removeEventListener("blur", blur);
      };
    },
  );

  onCleanup(() => {
    if (layer?.contains(document.activeElement)) restoreFocus();
  });

  return (
    <Show when={present()}>
      {(session) => (
        <Loading>
          <Surface
            anchor={session().value}
            open={!session().exit}
            id={props.id}
            label={props.label}
            class={props.class}
            close={close}
            layerRef={(element) => {
              layer = element;
            }}
            onExit={() => {
              if (finish()) props.onExit?.();
            }}
          >
            {props.children}
          </Surface>
        </Loading>
      )}
    </Show>
  );
}

type TriggerEvent<E extends Event> = E & { currentTarget: HTMLButtonElement };

export function DropdownMenu(
  props: Omit<MenuPopupProps, "anchor" | "id" | "onClose"> & {
    side?: "top" | "bottom";
    align?: "start" | "center" | "end";
    onOpen?: () => void;
    trigger: (trigger: {
      id: string;
      triggerId: string;
      open: () => boolean;
      /** For a menu that first has to know what is in it. */
      show: (button: HTMLButtonElement, focus?: "first" | "last") => void;
      toggle: (event: TriggerEvent<MouseEvent>) => void;
      onKeyDown: (event: TriggerEvent<KeyboardEvent>) => void;
    }) => Element;
  },
) {
  const id = createUniqueId();
  const [anchor, setAnchor] = createSignal<MenuAnchor>();
  const open = () => !!anchor();
  const start = (
    trigger: HTMLButtonElement,
    initialFocus?: "first" | "last",
  ) => {
    setAnchor({ trigger, side: props.side, align: props.align, initialFocus });
    props.onOpen?.();
  };
  return (
    <>
      {props.trigger({
        id,
        triggerId: `${id}-trigger`,
        open,
        show: start,
        toggle: (event) => {
          if (open()) setAnchor(undefined);
          else start(event.currentTarget);
        },
        onKeyDown: (event) => {
          const key = event.key;
          if (event.repeat && (key === "Enter" || key === " ")) {
            event.preventDefault();
            return;
          }
          if (open() && (key === "Escape" || key === "Tab")) {
            if (key === "Escape") event.preventDefault();
            setAnchor(undefined);
          } else if (
            !open() &&
            (key === "Enter" ||
              key === " " ||
              key === "ArrowDown" ||
              key === "ArrowUp")
          ) {
            event.preventDefault();
            start(event.currentTarget, key === "ArrowUp" ? "last" : "first");
          }
        },
      })}
      <MenuPopup
        anchor={anchor()}
        id={id}
        label={props.label}
        class={props.class}
        onClose={() => setAnchor(undefined)}
        restoreFocus={props.restoreFocus}
      >
        {props.children}
      </MenuPopup>
    </>
  );
}
