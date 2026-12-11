import { cn } from "@/core/utils";
import type { MenuAnchor } from "@/ui/menu-popup";
import { menuPresence } from "@/ui/menu-presence";
import { MenuScope, type Submenu } from "@/ui/menu-scope";
import { Portal } from "@solidjs/web";
import {
  createEffect,
  createSignal,
  createUniqueId,
  type Element,
  onCleanup,
  Show,
} from "solid-js";

type MenuSurfaceProps = {
  anchor: MenuAnchor;
  open: boolean;
  id?: string;
  label?: string;
  class?: string;
  onClose(): void;
  onExit(): void;
  restoreFocus?: () => void;
  children: (close: () => void, anchor: () => MenuAnchor) => Element;
};

const itemRoles =
  '[role="menuitem"],[role="menuitemcheckbox"],[role="menuitemradio"]';
const panelSelector = "[data-menu-panel]";

function enabledItems(panel: HTMLElement) {
  return Array.from(
    panel.querySelectorAll<HTMLButtonElement>(itemRoles),
  ).filter(
    (item) => !item.disabled && item.getAttribute("aria-disabled") !== "true",
  );
}
const viewportPadding = 4;
const anchorGap = 4;

function place(
  panel: HTMLElement,
  content: HTMLElement,
  anchor: MenuAnchor,
  submenu: boolean,
) {
  const rect = anchor.trigger?.getBoundingClientRect();
  const point = anchor.x !== undefined;
  const vertical = !point && !submenu && rect;
  if (vertical)
    panel.style.setProperty("--menu-trigger-width", `${rect.width}px`);

  const width = panel.offsetWidth;
  const style = getComputedStyle(panel);
  const height =
    content.offsetHeight +
    panel.offsetHeight -
    panel.clientHeight +
    Number.parseFloat(style.paddingTop || "0") +
    Number.parseFloat(style.paddingBottom || "0");
  const rightEdge = window.innerWidth - viewportPadding;
  const bottomEdge = window.innerHeight - viewportPadding;

  let side: "top" | "bottom" | "left" | "right";
  let left: number;
  let top: number;
  let availableHeight = bottomEdge - viewportPadding;
  if (vertical) {
    const gap = anchor.sideOffset ?? anchorGap;
    const above = rect.top - gap - viewportPadding;
    const below = bottomEdge - rect.bottom - gap;
    const preferred = anchor.side ?? "bottom";
    const flip =
      preferred === "bottom"
        ? height > below && above > below
        : height > above && below > above;
    side = flip ? (preferred === "bottom" ? "top" : "bottom") : preferred;
    availableHeight = side === "top" ? above : below;
    left =
      anchor.align === "end"
        ? rect.right - width
        : anchor.align === "center"
          ? rect.left + (rect.width - width) / 2
          : rect.left;
    left += (anchor.align === "end" ? -1 : 1) * (anchor.alignOffset ?? 0);
    top = side === "top" ? rect.top - gap : rect.bottom + gap;
  } else {
    const start = point ? anchor.x - 2 : (rect?.left ?? 0);
    const end = point ? anchor.x + 2 : (rect?.right ?? 0);
    side =
      end + width > rightEdge && start - viewportPadding > rightEdge - end
        ? "left"
        : "right";
    left = side === "right" ? end : start - width;
    top = point ? anchor.y : (rect?.top ?? 0) - 6;
  }

  panel.style.setProperty(
    "--menu-available-height",
    `${Math.max(0, Math.min(availableHeight, bottomEdge - viewportPadding))}px`,
  );
  if (side === "top") top -= panel.offsetHeight;
  const x = Math.max(viewportPadding, Math.min(left, rightEdge - width));
  const y = Math.max(
    viewportPadding,
    Math.min(top, bottomEdge - panel.offsetHeight),
  );
  const targetX = point
    ? anchor.x
    : ((submenu ? (side === "right" ? rect?.right : rect?.left) : rect?.left) ??
      x);
  const targetY = side === "top" ? panel.offsetHeight : 0;
  panel.style.left = `${x}px`;
  panel.style.top = `${y}px`;
  panel.style.transformOrigin = `${Math.max(0, Math.min(targetX - x, width))}px ${targetY}px`;
  panel.dataset.side = side;
}

function consume(event: Event) {
  event.preventDefault();
  event.stopImmediatePropagation();
}

function preventDismissalClick() {
  const options = { capture: true } as const;
  const stop = (event: Event) => {
    consume(event);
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

export function MenuSurface(props: MenuSurfaceProps) {
  const generatedId = createUniqueId();
  let layer!: HTMLDivElement;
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
      open: props.open,
      restoreFocus: props.restoreFocus,
    }),
    ({ anchor, open, restoreFocus }) => {
      if (!open) return;
      const active = document.activeElement;
      returnTo =
        anchor.trigger ?? (active instanceof HTMLElement ? active : undefined);
      restore = restoreFocus;
      enabled = true;

      const inside = (event: Event) =>
        event.target instanceof window.Element &&
        layer.contains(event.target) &&
        !!event.target.closest(panelSelector);
      const pointerDown = (event: PointerEvent) => {
        if (!enabled || inside(event)) return;
        consume(event);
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
    <Portal>
      <div ref={layer} class="pointer-events-none fixed inset-0 z-50">
        <Show when={props.open}>
          <div class="pointer-events-auto absolute inset-0" />
        </Show>
        <MenuPanel
          id={props.id ?? generatedId}
          anchor={props.anchor}
          open={props.open}
          label={props.label}
          class={props.class}
          close={close}
          onExit={props.onExit}
        >
          {() => props.children(close, () => props.anchor)}
        </MenuPanel>
      </div>
    </Portal>
  );
}

function MenuPanel(props: {
  id: string;
  anchor: MenuAnchor;
  open: boolean;
  label?: string;
  class?: string;
  close: () => void;
  onExit?: () => void;
  closeSubmenu?: () => void;
  context?: boolean;
  children: () => Element;
}) {
  const [submenu, setSubmenu] = createSignal<Submenu>();
  const [submenuPresent, finishSubmenu] = menuPresence(submenu);
  let panel!: HTMLDivElement;
  let content!: HTMLDivElement;
  let roving: HTMLElement | undefined;
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;
  let pending: Submenu | undefined;
  let search = "";
  let searchAt = 0;
  let focusChild = false;

  const items = () => enabledItems(panel);
  const focusItem = (item: HTMLElement | undefined) => {
    (item ?? panel).focus({ preventScroll: true });
    item?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  };
  const cancelHover = () => {
    clearTimeout(hoverTimer);
    hoverTimer = undefined;
    pending = undefined;
  };
  const openSubmenu = (next: Submenu, focus: boolean) => {
    if (submenu() === next) {
      cancelHover();
      if (focus) {
        const child = document.getElementById(next.id);
        if (child)
          (enabledItems(child)[0] ?? child).focus({ preventScroll: true });
      }
      return;
    }
    if (focus) {
      cancelHover();
      focusChild = true;
      setSubmenu(next);
    } else if (pending !== next) {
      cancelHover();
      pending = next;
      hoverTimer = setTimeout(() => {
        focusChild = false;
        setSubmenu(next);
        hoverTimer = undefined;
        pending = undefined;
      }, 100);
    }
  };

  createEffect(
    () => ({
      open: props.open,
      anchor: props.anchor,
      submenu: !!props.closeSubmenu,
      closeSubmenu: props.closeSubmenu,
      close: props.close,
      id: props.id,
      onExit: props.onExit,
    }),
    ({ open, anchor, submenu: child, closeSubmenu, close, id, onExit }) => {
      if (!open) {
        cancelHover();
        setSubmenu(undefined);
        if (!onExit) return;
        const finish = (event?: AnimationEvent) => {
          if (!event || event.target === panel) onExit();
        };
        const timeout = setTimeout(
          finish,
          window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
            ? 0
            : 120,
        );
        panel.addEventListener("animationend", finish);
        return () => {
          clearTimeout(timeout);
          panel.removeEventListener("animationend", finish);
        };
      }

      setSubmenu(undefined);
      const assignedId =
        anchor.trigger && !anchor.trigger.id ? `${id}-trigger` : undefined;
      if (anchor.trigger) {
        if (assignedId) anchor.trigger.id = assignedId;
        panel.setAttribute("aria-labelledby", anchor.trigger.id);
      } else {
        panel.removeAttribute("aria-labelledby");
      }
      const position = () => place(panel, content, anchor, child);
      position();
      if (!child || anchor.initialFocus) {
        const choices = items();
        focusItem(anchor.initialFocus === "last" ? choices.at(-1) : choices[0]);
      }
      const resize =
        typeof ResizeObserver === "undefined"
          ? undefined
          : new ResizeObserver(position);
      resize?.observe(panel);
      resize?.observe(content);
      if (anchor.trigger) resize?.observe(anchor.trigger);
      if (anchor.trigger?.parentElement)
        resize?.observe(anchor.trigger.parentElement);

      const mutation = new MutationObserver(() => {
        position();
        if (document.activeElement === panel) {
          focusItem(items()[0]);
        }
      });
      mutation.observe(content, { childList: true, subtree: true });

      const keyDown = (event: KeyboardEvent) => {
        if (
          event.defaultPrevented ||
          event.isComposing ||
          event.ctrlKey ||
          event.altKey ||
          event.metaKey
        )
          return;
        const key = event.key;
        if (event.repeat && (key === "Enter" || key === " ")) {
          consume(event);
          return;
        }
        if (key === "Tab") {
          close();
          event.stopPropagation();
          return;
        }
        if (key === "Escape") {
          consume(event);
          close();
          return;
        }
        if (key === "ArrowLeft" && closeSubmenu) {
          consume(event);
          closeSubmenu();
          return;
        }
        const choices = items();
        const index = choices.indexOf(
          document.activeElement as HTMLButtonElement,
        );
        const current = choices[index];
        if (
          key === "Enter" ||
          key === " " ||
          (key === "ArrowRight" && current?.hasAttribute("aria-haspopup"))
        ) {
          consume(event);
          current?.click();
          return;
        }
        if (!choices.length) return;
        if (
          key === "ArrowDown" ||
          key === "ArrowUp" ||
          key === "Home" ||
          key === "End"
        ) {
          consume(event);
          if (key === "Home" || (key === "ArrowDown" && index < 0))
            focusItem(choices[0]);
          else if (key === "End" || index < 0) focusItem(choices.at(-1));
          else {
            const delta = key === "ArrowDown" ? 1 : -1;
            focusItem(
              choices[(index + delta + choices.length) % choices.length],
            );
          }
          return;
        }
        if (key.length !== 1) return;
        consume(event);
        const now = performance.now();
        const letter = key.toLocaleLowerCase();
        search = now - searchAt > 700 ? letter : search + letter;
        searchAt = now;
        const repeated = Array.from(search).every(
          (character) => character === letter,
        );
        const query = repeated ? letter : search;
        const offset = repeated ? index + 1 : Math.max(0, index);
        for (let step = 0; step < choices.length; step++) {
          const item = choices[(offset + step) % choices.length];
          const text = item.dataset.menuText ?? item.textContent ?? "";
          if (text.trim().toLocaleLowerCase().startsWith(query)) {
            focusItem(item);
            break;
          }
        }
      };

      const focusIn = (event: FocusEvent) => {
        const target = event.target;
        if (!(target instanceof HTMLElement) || !target.matches(itemRoles))
          return;
        if (roving && roving !== target) roving.tabIndex = -1;
        target.tabIndex = 0;
        roving = target;
        if (pending && pending.trigger !== target) cancelHover();
        const activeSubmenu = submenu();
        if (activeSubmenu && activeSubmenu.trigger !== target)
          setSubmenu(undefined);
      };
      const pointerMove = (event: PointerEvent) => {
        if (
          event.pointerType === "touch" ||
          !(event.target instanceof window.Element)
        )
          return;
        const item = event.target.closest<HTMLButtonElement>(itemRoles);
        if (
          !item ||
          item.disabled ||
          item.getAttribute("aria-disabled") === "true"
        )
          return;
        if (document.activeElement !== item)
          item.focus({ preventScroll: true });
        if (!item.hasAttribute("aria-haspopup")) {
          cancelHover();
          setSubmenu(undefined);
        }
      };

      panel.addEventListener("keydown", keyDown);
      panel.addEventListener("focusin", focusIn);
      panel.addEventListener("pointermove", pointerMove);
      panel.addEventListener("pointerleave", cancelHover);
      window.addEventListener("resize", position);
      if (child) document.addEventListener("scroll", position, true);
      if (
        document.activeElement instanceof HTMLElement &&
        document.activeElement.matches(itemRoles) &&
        panel.contains(document.activeElement)
      ) {
        roving = document.activeElement;
        roving.tabIndex = 0;
      }
      return () => {
        cancelHover();
        search = "";
        panel.removeEventListener("keydown", keyDown);
        panel.removeEventListener("focusin", focusIn);
        panel.removeEventListener("pointermove", pointerMove);
        panel.removeEventListener("pointerleave", cancelHover);
        window.removeEventListener("resize", position);
        if (child) document.removeEventListener("scroll", position, true);
        resize?.disconnect();
        mutation.disconnect();
        if (assignedId && anchor.trigger?.id === assignedId)
          anchor.trigger.removeAttribute("id");
      };
    },
  );

  return (
    <>
      <div
        ref={panel}
        id={props.id}
        role="menu"
        aria-label={props.label}
        aria-orientation="vertical"
        aria-hidden={props.open ? undefined : "true"}
        inert={!props.open}
        tabindex={-1}
        style={{
          "min-width": `min(var(--menu-content-min-width, ${props.closeSubmenu ? (props.context ? 8 : 9) : 12}rem), calc(100vw - 8px))`,
          "max-height":
            "min(var(--menu-available-height, calc(100vh - 8px)), var(--menu-content-max-height, 100vh))",
        }}
        data-menu-panel=""
        data-slot={
          props.closeSubmenu
            ? "menu-sub-content"
            : props.anchor.x === undefined
              ? "dropdown-menu-content"
              : "context-menu-content"
        }
        data-state={props.open ? "open" : "closed"}
        data-open={props.open ? "" : undefined}
        data-closed={props.open ? undefined : ""}
        class={cn(
          "fixed max-w-[calc(100vw-8px)] overflow-x-hidden overflow-y-auto overscroll-contain rounded-3xl bg-popover p-1.5 text-popover-foreground shadow-lg ring-1 ring-foreground/5 duration-100 outline-none data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-closed:overflow-hidden dark:ring-foreground/10 data-open:pointer-events-auto data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95 motion-reduce:animate-none",
          !props.closeSubmenu &&
            props.anchor.x === undefined &&
            "w-(--menu-trigger-width)",
          props.class,
        )}
      >
        <div ref={content} role="presentation">
          <MenuScope value={{ close: props.close, submenu, openSubmenu }}>
            {props.children()}
          </MenuScope>
        </div>
      </div>
      <Show when={submenuPresent()}>
        {(session) => (
          <MenuPanel
            id={session().value.id}
            anchor={{
              trigger: session().value.trigger,
              initialFocus: focusChild ? "first" : undefined,
            }}
            open={props.open && !session().exit}
            close={props.close}
            context={props.context ?? props.anchor.x !== undefined}
            onExit={finishSubmenu}
            closeSubmenu={() => {
              const { trigger } = session().value;
              setSubmenu(undefined);
              trigger.focus({ preventScroll: true });
            }}
          >
            {() => session().value.children()}
          </MenuPanel>
        )}
      </Show>
    </>
  );
}
