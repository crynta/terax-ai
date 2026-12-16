import { cn } from "@/core/utils";
import { Button } from "@/ui/button";
import { Tooltip } from "@/ui/Tooltip";
import type { ComponentProps, JSX } from "@solidjs/web";
import { omit } from "solid-js";

export function ScmTooltip(
  props: Omit<ComponentProps<typeof Button>, "as"> & {
    label: string;
    side: "top" | "bottom" | "left" | "right";
    wide?: boolean;
    wrap?: boolean;
  },
) {
  const button = omit(props, "label", "side", "wide", "wrap", "class");
  function Anchor(
    anchor: Omit<JSX.IntrinsicElements["span"], "onFocus" | "onBlur"> & {
      onFocus?: JSX.EventHandler<HTMLSpanElement, FocusEvent>;
      onBlur?: JSX.EventHandler<HTMLSpanElement, FocusEvent>;
    },
  ) {
    return (
      // biome-ignore lint/a11y/useSemanticElements: Keep the tooltip anchor inline around a single control.
      <span
        {...omit(anchor, "aria-describedby", "onFocus", "onBlur")}
        tabindex={props.disabled ? 0 : undefined}
        role="group"
        aria-label={
          props.disabled ? (props["aria-label"] ?? props.label) : undefined
        }
        aria-describedby={
          props.disabled ? anchor["aria-describedby"] : undefined
        }
        class={cn(
          "inline-flex",
          props.disabled &&
            "cursor-not-allowed rounded-md focus-visible:outline-2 focus-visible:outline-ring",
        )}
        onFocusIn={(event) => anchor.onFocus?.(event)}
        onFocusOut={(event) => anchor.onBlur?.(event)}
      >
        <Button
          type="button"
          {...button}
          class={cn(props.wide && "w-full", props.class)}
          aria-describedby={
            props.disabled ? undefined : anchor["aria-describedby"]
          }
        />
      </span>
    );
  }
  return (
    <Tooltip
      label={props.label}
      side={props.side}
      delay={800}
      class={cn(
        "border border-border/70 bg-zinc-950 text-[10.5px] text-zinc-100 shadow-lg shadow-black/30 dark:border-border/60 dark:bg-zinc-950 dark:text-zinc-100",
        props.wrap && "max-w-64",
      )}
    >
      {(Trigger) => <Trigger as={Anchor} />}
    </Tooltip>
  );
}
