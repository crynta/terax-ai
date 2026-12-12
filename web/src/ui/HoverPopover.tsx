import { cn } from "@/core/utils";
import { Placement, floatingSurface } from "@/ui/popoverStyles";
import { Anchor, Content, Portal, Root } from "@kobalte/core/popover";
import {
  createSignal,
  createUniqueId,
  onCleanup,
  type Element,
} from "solid-js";

export function HoverPopover(props: {
  label: string;
  class?: string;
  trigger: (anchor: {
    id: string;
    open: boolean;
    show(): void;
    leave(): void;
    enter(event: PointerEvent): void;
  }) => Element;
  children: Element;
}) {
  const id = createUniqueId();
  const [open, setOpen] = createSignal(false);
  let timer: number | undefined;
  const cancel = () => window.clearTimeout(timer);
  const show = () => {
    cancel();
    setOpen(true);
  };
  // The context card uses zero-delay timers on both sides of the trigger/content boundary.
  const leave = () => {
    cancel();
    timer = window.setTimeout(() => setOpen(false), 0);
  };
  const enter = (event: PointerEvent) => {
    if (event.pointerType !== "touch") show();
  };
  onCleanup(cancel);
  return (
    <Root open={open()} onOpenChange={setOpen} placement="top-end" gutter={4}>
      {props.trigger({
        id,
        get open() {
          return open();
        },
        show,
        leave,
        enter,
      })}
      <Portal>
        <Placement>
          {(placement) => (
            <Content
              data-placement={placement()}
              id={id}
              aria-label={props.label}
              onPointerEnter={cancel}
              onPointerLeave={leave}
              class={cn(
                floatingSurface,
                "w-72 overflow-hidden p-0 text-sm",
                props.class,
              )}
            >
              {props.children}
            </Content>
          )}
        </Placement>
      </Portal>
    </Root>
  );
}

export { Anchor as HoverAnchor };
