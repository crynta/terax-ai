import { cn } from "@/core/utils";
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
          "size-full overflow-y-auto rounded-[inherit] outline-none",
          props.horizontal ? "overflow-x-auto" : "overflow-x-hidden",
          props.viewportProps?.class,
        )}
      >
        {props.children}
      </div>
    </div>
  );
}
