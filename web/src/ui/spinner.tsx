import { Icon } from "@/ui/Icon";
import { Loading03Icon } from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";

export function Spinner(props: JSX.IntrinsicElements["svg"]) {
  return (
    <Icon
      icon={Loading03Icon}
      strokeWidth={2}
      role="status"
      aria-label="Loading"
      class={cn("size-4 animate-spin", props.class)}
      {...omit(props, "class")}
    />
  );
}
