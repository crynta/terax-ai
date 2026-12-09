import { dropdownMenuSurface, menuSurface } from "@/ui/menuStyles";
import { Content, Item, Portal, Root } from "@kobalte/core/dropdown-menu";
import { cn } from "@/core/utils";
import { Placement } from "@/ui/popoverStyles";
import type { Element } from "solid-js";

export default function DropdownPanel(props: {
  anchor: HTMLButtonElement;
  id: string;
  label: string;
  class: string;
  close(): void;
  children: (item: typeof Item) => Element;
}) {
  return (
    <Root
      defaultOpen
      placement="top-start"
      gutter={4}
      fitViewport
      getAnchorRect={() => props.anchor.getBoundingClientRect()}
      onOpenChange={(open) => {
        if (!open) props.close();
      }}
    >
      <Portal>
        <Placement>
          {(placement) => (
            <Content
              data-placement={placement()}
              id={props.id}
              aria-label={props.label}
              class={cn(menuSurface, dropdownMenuSurface, props.class)}
              onCloseAutoFocus={(event) => {
                event.preventDefault();
                if (props.anchor.isConnected)
                  props.anchor.focus({ preventScroll: true });
              }}
            >
              {props.children(Item)}
            </Content>
          )}
        </Placement>
      </Portal>
    </Root>
  );
}
