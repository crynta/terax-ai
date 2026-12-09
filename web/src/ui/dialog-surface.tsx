import { cn } from "@/core/utils";
import { buttonVariants } from "@/ui/button";
import type { DialogProps } from "@/ui/dialog";
import { Icon } from "@/ui/Icon";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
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
import { Show } from "solid-js";

export function DialogSurface(
  props: DialogProps & { alert?: boolean; restoreFocus: Element | null },
) {
  const Surface = props.alert ? AlertContent : Content;
  const slot = props.alert ? "alert-dialog" : "dialog";
  let content: HTMLElement | undefined;
  return (
    <Root open onOpenChange={(open) => !open && props.onDismiss()}>
      <Portal>
        <Overlay
          data-slot={`${slot}-overlay`}
          class={cn(
            "fixed inset-0 z-50 bg-black/30 duration-100 supports-backdrop-filter:backdrop-blur-sm data-expanded:animate-in data-expanded:fade-in-0 data-closed:animate-out data-closed:fade-out-0",
            !props.alert && "isolate",
          )}
        />
        <Surface
          ref={(element) => {
            content = element;
          }}
          data-slot={`${slot}-content`}
          aria-modal="true"
          data-shortcut-scope={props.shortcutScope}
          data-size={props.alert ? "default" : undefined}
          class={cn(
            "fixed top-1/2 left-1/2 z-50 grid w-full -translate-x-1/2 -translate-y-1/2 gap-6 rounded-4xl bg-popover p-6 text-sm text-popover-foreground shadow-xl ring-1 ring-foreground/5 duration-100 outline-none dark:ring-foreground/10 data-expanded:animate-in data-expanded:fade-in-0 data-expanded:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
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
            if (props.alert) event.preventDefault();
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
