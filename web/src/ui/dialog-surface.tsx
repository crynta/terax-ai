import { cn } from "@/core/utils";
import { buttonVariants } from "@/ui/button";
import type { DialogProps } from "@/ui/dialog";
import { Icon } from "@/ui/Icon";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import { Content as AlertContent } from "@kobalte/core/alert-dialog";
import {
  CloseButton,
  Content,
  Description,
  Overlay,
  Portal,
  Root,
  Title,
} from "@kobalte/core/dialog";
import { onCleanup, Show } from "solid-js";

type ScrollPositions = Map<Element, { top: number; left: number }>;

function matchingClone(
  source: Element,
  content: Element,
  clone: Element,
): Element | undefined {
  if (source === content) return clone;
  const parent = source.parentElement;
  if (!parent) return;
  const index = Array.prototype.indexOf.call(parent.children, source);
  return matchingClone(parent, content, clone)?.children[index];
}

function playExit(
  content: HTMLElement,
  overlay: HTMLElement,
  scrollPositions: ScrollPositions,
) {
  const { ownerDocument } = content;
  const win = ownerDocument.defaultView;
  if (!win || win.matchMedia?.("(prefers-reduced-motion: reduce)").matches)
    return;

  // Release the dismissable layer and focus trap immediately. Only its
  // pixels stay on screen for the exit animation.
  const exit = ownerDocument.createElement("div");
  exit.setAttribute("inert", "");
  exit.setAttribute("aria-hidden", "true");
  exit.style.pointerEvents = "none";

  const surface = content.cloneNode(true) as HTMLElement;
  const backdrop = overlay.cloneNode(false) as HTMLElement;
  for (const clone of [backdrop, surface]) {
    clone.removeAttribute("id");
    clone.removeAttribute("role");
    clone.removeAttribute("aria-modal");
    clone.removeAttribute("data-expanded");
    clone.removeAttribute("data-shortcut-scope");
    clone.setAttribute("data-closed", "");
    clone.style.pointerEvents = "none";
    exit.append(clone);
  }
  for (const element of surface.querySelectorAll("[id], [autofocus]")) {
    element.removeAttribute("id");
    element.removeAttribute("autofocus");
  }

  if (overlay.isConnected) overlay.before(exit);
  else ownerDocument.body.append(exit);

  for (const [source, { top, left }] of scrollPositions) {
    if (!content.contains(source)) continue;
    const target = matchingClone(source, content, surface);
    if (!target) continue;
    target.scrollTop = top;
    target.scrollLeft = left;
  }

  // The animation can be paused in an inactive window.
  const timer = win.setTimeout(() => exit.remove(), 150);
  surface.addEventListener("animationend", (event) => {
    if (event.target !== surface) return;
    win.clearTimeout(timer);
    exit.remove();
  });
}

export function DialogSurface(
  props: DialogProps & { alert?: boolean; restoreFocus: Element | null },
) {
  const Surface = props.alert ? AlertContent : Content;
  const slot = props.alert ? "alert-dialog" : "dialog";
  let content: HTMLElement | undefined;
  let overlay: HTMLElement | undefined;
  const scrollPositions: ScrollPositions = new Map();
  const rememberScroll = (event: Event) => {
    const source = event.target;
    if (!(source instanceof Element)) return;
    const { scrollTop: top, scrollLeft: left } = source;
    if (top || left) scrollPositions.set(source, { top, left });
    else scrollPositions.delete(source);
  };
  onCleanup(() => {
    content?.removeEventListener("scroll", rememberScroll, true);
    if (content && overlay) playExit(content, overlay, scrollPositions);
    scrollPositions.clear();
  });
  return (
    <Root open onOpenChange={(open) => !open && props.onDismiss()}>
      <Portal>
        <Overlay
          ref={(element) => {
            overlay = element;
          }}
          data-slot={`${slot}-overlay`}
          class={cn(
            "fixed inset-0 z-50 bg-black/30 duration-100 supports-backdrop-filter:backdrop-blur-sm motion-safe:data-expanded:animate-in motion-safe:data-expanded:fade-in-0 motion-safe:data-closed:animate-out motion-safe:data-closed:fade-out-0",
            !props.alert && "isolate",
          )}
        />
        <Surface
          ref={(element) => {
            content = element;
            content.addEventListener("scroll", rememberScroll, true);
          }}
          data-slot={`${slot}-content`}
          aria-modal="true"
          data-shortcut-scope={props.shortcutScope}
          data-size={props.alert ? "default" : undefined}
          class={cn(
            "fixed top-1/2 left-1/2 z-50 grid w-full -translate-x-1/2 -translate-y-1/2 gap-6 rounded-4xl bg-popover p-6 text-sm text-popover-foreground shadow-xl ring-1 ring-foreground/5 duration-100 outline-none dark:ring-foreground/10 motion-safe:data-expanded:animate-in motion-safe:data-expanded:fade-in-0 motion-safe:data-expanded:zoom-in-95 motion-safe:data-closed:animate-out motion-safe:data-closed:fade-out-0 motion-safe:data-closed:zoom-out-95",
            props.alert
              ? "group/alert-dialog-content max-w-xs sm:max-w-md"
              : "max-w-[calc(100%-2rem)] sm:max-w-md",
            props.wide && "sm:max-w-[440px]",
            props.class,
          )}
          onOpenAutoFocus={(event) => {
            const target =
              props.initialFocus?.() ??
              content?.querySelector<HTMLElement>(
                "[data-dialog-initial-focus], [autofocus]",
              );
            if (target) {
              event.preventDefault();
              target.focus({ preventScroll: true });
            }
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            if (
              document.activeElement === document.body &&
              props.restoreFocus instanceof HTMLElement &&
              props.restoreFocus.isConnected
            ) {
              props.restoreFocus.focus({ preventScroll: true });
            }
          }}
          onInteractOutside={(event) => {
            if (props.alert || props.keepOpenOutside) event.preventDefault();
          }}
          onEscapeKeyDown={props.onEscapeKeyDown}
          onKeyDown={props.onKeyDown}
        >
          <div
            data-slot={`${slot}-header`}
            class={cn(
              props.alert
                ? "grid grid-rows-[auto_1fr] place-items-center gap-1.5 text-center sm:place-items-start sm:text-left"
                : "flex flex-col gap-1.5",
              props.hideHeader && "sr-only",
            )}
          >
            <Title
              data-slot={`${slot}-title`}
              class={
                props.alert
                  ? "font-heading text-lg font-medium"
                  : "font-heading text-base leading-none font-medium"
              }
            >
              {props.title}
            </Title>
            <Show when={props.description}>
              <Description
                data-slot={`${slot}-description`}
                class={cn(
                  "text-sm text-muted-foreground *:[a]:underline *:[a]:underline-offset-3 *:[a]:hover:text-foreground",
                  props.alert && "text-balance md:text-pretty",
                )}
              >
                {props.description}
              </Description>
            </Show>
          </div>
          {props.children}
          <Show when={!props.alert && props.showCloseButton !== false}>
            <CloseButton
              data-slot="dialog-close"
              aria-label="Close"
              class={buttonVariants({
                variant: "ghost",
                size: "icon-sm",
                class: "absolute top-4 right-4 bg-secondary",
              })}
            >
              <Icon icon={Cancel01Icon} strokeWidth={2} />
            </CloseButton>
          </Show>
        </Surface>
      </Portal>
    </Root>
  );
}
