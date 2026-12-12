import { usePopperContext } from "@kobalte/core/popper";
import type { Element } from "solid-js";

export const floatingSurface =
  "z-50 origin-(--kb-popper-content-transform-origin) rounded-3xl bg-popover text-popover-foreground shadow-lg ring-1 ring-foreground/5 outline-hidden duration-100 dark:ring-foreground/10 data-expanded:animate-in data-expanded:fade-in-0 data-expanded:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95 data-[placement^=bottom]:slide-in-from-top-2 data-[placement^=left]:slide-in-from-right-2 data-[placement^=right]:slide-in-from-left-2 data-[placement^=top]:slide-in-from-bottom-2";

export function Placement(props: {
  children: (placement: () => string) => Element;
}) {
  return props.children(usePopperContext().currentPlacement);
}
