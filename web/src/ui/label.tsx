import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";

function Label(props: JSX.IntrinsicElements["label"]) {
  const rest = omit(props, "class", "for");
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: Callers associate the label using for or a nested control.
    <label
      for={props.for}
      data-slot="label"
      class={cn(
        "flex items-center gap-2 text-sm leading-none font-medium select-none group-data-[disabled=true]:pointer-events-none group-data-[disabled=true]:opacity-50 peer-disabled:cursor-not-allowed peer-disabled:opacity-50",
        props.class,
      )}
      {...rest}
    />
  );
}

export { Label };
