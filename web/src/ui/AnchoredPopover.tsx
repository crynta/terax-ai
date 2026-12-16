import { cn } from "@/core/utils";
import { Placement, floatingSurface } from "@/ui/popoverStyles";
import { Root, Portal, Content } from "@kobalte/core/popover";
import { onSettled, untrack, type Element } from "solid-js";

export default function AnchoredPopover(props: {
  anchor: HTMLElement;
  label: string;
  id?: string;
  placement?: "top-start" | "top-end" | "bottom-start" | "bottom-end";
  point?: { x: number; y: number };
  class?: string;
  offset?: number;
  padding?: number;
  initialFocus?: string;
  onClose(): void;
  children: Element;
}) {
  const gutter = untrack(() => props.offset ?? 4);
  let panel!: HTMLDivElement;
  let outside = false;
  onSettled(() => {
    const target = props.initialFocus
      ? panel.querySelector<HTMLElement>(props.initialFocus)
      : null;
    (target ?? panel).focus({ preventScroll: true });
    const anchor = props.anchor;
    return () => {
      if (
        !outside &&
        anchor.isConnected &&
        (panel.contains(document.activeElement) ||
          document.activeElement === document.body)
      )
        anchor.focus({ preventScroll: true });
    };
  });
  return (
    <Root
      defaultOpen
      anchorRef={() => props.anchor}
      getAnchorRect={(anchor) => props.point ?? anchor?.getBoundingClientRect()}
      placement={props.placement ?? "bottom-start"}
      gutter={gutter}
      overflowPadding={props.padding ?? 8}
      fitViewport
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
    >
      <Portal>
        <Placement>
          {(placement) => (
            <Content
              data-placement={placement()}
              ref={panel}
              id={props.id}
              aria-label={props.label}
              class={cn(
                floatingSurface,
                "flex w-72 max-h-(--kb-popper-content-available-height) flex-col gap-4 overflow-auto p-4 text-sm",
                props.class,
              )}
              onInteractOutside={(event) => {
                if (
                  props.anchor.contains(
                    event.detail.originalEvent.target as Node,
                  )
                )
                  event.preventDefault();
                else outside = true;
              }}
            >
              {props.children}
            </Content>
          )}
        </Placement>
      </Portal>
    </Root>
  );
}
