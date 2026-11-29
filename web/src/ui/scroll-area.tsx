import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";
import "./scroll-area.css";

export function ScrollArea(
  props: JSX.IntrinsicElements["div"] & {
    horizontal?: boolean;
    viewportProps?: JSX.IntrinsicElements["div"];
  },
) {
  const rest = omit(props, "class", "children", "horizontal", "viewportProps");
  return (
    <div data-slot="scroll-area" class={cn("relative", props.class)} {...rest}>
      <div
        data-slot="scroll-area-viewport"
        tabindex={0}
        {...(props.viewportProps ?? {})}
        class={cn(
          "size-full overflow-y-auto rounded-[inherit] transition-[color,box-shadow] outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-1",
          props.horizontal ? "overflow-x-auto" : "overflow-x-hidden",
          props.viewportProps?.class,
        )}
      >
        {props.children}
      </div>
    </div>
  );
}
