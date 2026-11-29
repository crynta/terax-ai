import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";

function Kbd(props: JSX.IntrinsicElements["kbd"]) {
  const rest = omit(props, "class");
  return (
    <kbd
      data-slot="kbd"
      class={cn(
        "pointer-events-none inline-flex h-5.5 w-fit min-w-5.5 items-center justify-center gap-1 rounded-lg bg-muted px-1.5 font-sans text-xs font-medium text-muted-foreground select-none in-data-[slot=input-group]:bg-input in-data-[slot=tooltip-content]:bg-background/20 in-data-[slot=tooltip-content]:text-background dark:in-data-[slot=tooltip-content]:bg-background/10 [&_svg:not([class*='size-'])]:size-3",
        props.class,
      )}
      {...rest}
    />
  );
}

function KbdGroup(props: JSX.IntrinsicElements["kbd"]) {
  const rest = omit(props, "class");
  return (
    <kbd
      data-slot="kbd-group"
      class={cn("inline-flex items-center gap-1", props.class)}
      {...rest}
    />
  );
}

export { Kbd, KbdGroup };
