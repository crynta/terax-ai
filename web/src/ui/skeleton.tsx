import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";

function Skeleton(props: JSX.IntrinsicElements["div"]) {
  const rest = omit(props, "class");
  return (
    <div
      data-slot="skeleton"
      class={cn("animate-pulse rounded-2xl bg-muted", props.class)}
      {...rest}
    />
  );
}

export { Skeleton };
