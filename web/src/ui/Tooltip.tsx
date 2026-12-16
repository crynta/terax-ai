import { Placement } from "@/ui/popoverStyles";
import { cn } from "@/core/utils";
import { Root, Trigger, Portal, Content } from "@kobalte/core/tooltip";
import type { Element } from "solid-js";

export function Tooltip(props: {
  label: string;
  side?: "top" | "bottom" | "left" | "right";
  delay?: number;
  class?: string;
  children: (trigger: typeof Trigger) => Element;
}) {
  return (
    <Root
      placement={props.side ?? "top"}
      openDelay={props.delay ?? 0}
      closeDelay={0}
      gutter={0}
    >
      {props.children(Trigger)}
      <Portal>
        <Placement>
          {(placement) => (
            <Content
              data-placement={placement()}
              data-slot="tooltip-content"
              class={cn(
                "z-50 inline-flex w-fit max-w-xs origin-(--kb-tooltip-content-transform-origin) items-center gap-1.5 rounded-xl bg-foreground px-3 py-1.5 text-xs text-background data-[placement^=bottom]:slide-in-from-top-2 data-[placement^=left]:slide-in-from-right-2 data-[placement^=right]:slide-in-from-left-2 data-[placement^=top]:slide-in-from-bottom-2 data-expanded:animate-in data-expanded:fade-in-0 data-expanded:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
                props.class,
              )}
            >
              {props.label}
            </Content>
          )}
        </Placement>
      </Portal>
    </Root>
  );
}
