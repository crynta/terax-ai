import { dropdownMenuSurface, menuSurface } from "@/ui/menuStyles";
import { cn } from "@/core/utils";
import { Placement } from "@/ui/popoverStyles";
import {
  Root,
  Content,
  Portal,
  Trigger,
  Item,
  Group,
  GroupLabel,
  Separator,
} from "@kobalte/core/dropdown-menu";
import { createSignal, onCleanup, type Element } from "solid-js";

export function Dropdown(props: {
  label: string;
  side?: "top" | "bottom";
  align?: "start" | "end";
  class?: string;
  restoreFocus?: () => void;
  onOpen?: () => void;
  trigger: (TriggerComponent: typeof Trigger) => Element;
  children: (close: (afterClose?: () => void) => void) => Element;
}) {
  const [open, setOpen] = createSignal(false);
  let action: (() => void) | undefined;
  let disposed = false;
  onCleanup(() => {
    disposed = true;
  });
  return (
    <Root
      open={open()}
      placement={`${props.side ?? "bottom"}-${props.align ?? "start"}`}
      gutter={4}
      fitViewport
      onOpenChange={(value) => {
        setOpen(value);
        if (value) props.onOpen?.();
      }}
    >
      {props.trigger(Trigger)}
      <Portal>
        <Placement>
          {(placement) => (
            <Content
              data-placement={placement()}
              aria-label={props.label}
              class={cn(menuSurface, dropdownMenuSurface, props.class)}
              onCloseAutoFocus={() => {
                const run = action;
                action = undefined;
                // Kobalte restores its trigger at the end of this callback.
                queueMicrotask(() => {
                  if (disposed || open()) return;
                  props.restoreFocus?.();
                  run?.();
                });
              }}
            >
              {props.children((afterClose) => {
                action = afterClose;
                setOpen(false);
              })}
            </Content>
          )}
        </Placement>
      </Portal>
    </Root>
  );
}

export {
  Group as DropdownGroup,
  GroupLabel as DropdownGroupLabel,
  Item as DropdownItem,
  Separator as DropdownSeparator,
};
