import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";

export function Separator(
  props: JSX.IntrinsicElements["div"] & {
    orientation?: "horizontal" | "vertical";
    decorative?: boolean;
  },
) {
  const rest = omit(props, "class", "orientation", "decorative");
  return (
    // biome-ignore lint/a11y/useAriaPropsSupportedByRole: Only a semantic separator receives aria-orientation.
    <div
      data-slot="separator"
      data-orientation={props.orientation ?? "horizontal"}
      role={props.decorative === false ? "separator" : "none"}
      aria-orientation={
        props.decorative === false && props.orientation === "vertical"
          ? "vertical"
          : undefined
      }
      class={cn(
        "shrink-0 bg-border data-horizontal:h-px data-horizontal:w-full data-vertical:w-px data-vertical:self-stretch",
        props.class,
      )}
      {...rest}
    />
  );
}
