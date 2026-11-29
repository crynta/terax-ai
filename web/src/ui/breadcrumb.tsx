import { Icon } from "@/ui/Icon";
import {
  ArrowRight01Icon,
  MoreHorizontalCircle01Icon,
} from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import { dynamic, type JSX } from "@solidjs/web";
import { omit } from "solid-js";

function Breadcrumb(props: JSX.IntrinsicElements["nav"]) {
  const rest = omit(props, "class");
  return (
    <nav
      aria-label="breadcrumb"
      data-slot="breadcrumb"
      class={cn("min-w-0", props.class)}
      {...rest}
    />
  );
}

function BreadcrumbList(props: JSX.IntrinsicElements["ol"]) {
  const rest = omit(props, "class");
  return (
    <ol
      data-slot="breadcrumb-list"
      class={cn(
        "flex flex-nowrap items-center w-full whitespace-nowrap overflow-x-auto gap-1.5 text-sm text-muted-foreground sm:gap-2.5",
        props.class,
      )}
      {...rest}
    />
  );
}

function BreadcrumbItem(props: JSX.IntrinsicElements["li"]) {
  const rest = omit(props, "class");
  return (
    <li
      data-slot="breadcrumb-item"
      class={cn("inline-flex items-center gap-1.5", props.class)}
      {...rest}
    />
  );
}

function BreadcrumbLink(
  props: JSX.IntrinsicElements["a"] & {
    as?: "a" | "button";
  },
) {
  const rest = omit(props, "as", "class");
  const Comp = dynamic(() => props.as ?? "a");

  return (
    <Comp
      type={props.as === "button" ? "button" : undefined}
      data-slot="breadcrumb-link"
      class={cn("transition-colors hover:text-foreground", props.class)}
      {...rest}
    />
  );
}

function BreadcrumbPage(props: JSX.IntrinsicElements["span"]) {
  const rest = omit(props, "class");
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: The current breadcrumb is a disabled link.
    // biome-ignore lint/a11y/useSemanticElements: The current page is shown as a disabled link with no navigation target.
    <span
      data-slot="breadcrumb-page"
      role="link"
      aria-disabled="true"
      aria-current="page"
      class={cn("font-normal text-foreground", props.class)}
      {...rest}
    />
  );
}

function BreadcrumbSeparator(props: JSX.IntrinsicElements["li"]) {
  const rest = omit(props, "children", "class");
  return (
    <li
      data-slot="breadcrumb-separator"
      role="presentation"
      aria-hidden="true"
      class={cn("[&>svg]:size-3.5", props.class)}
      {...rest}
    >
      {props.children ?? <Icon icon={ArrowRight01Icon} strokeWidth={2} />}
    </li>
  );
}

function BreadcrumbEllipsis(props: JSX.IntrinsicElements["span"]) {
  const rest = omit(props, "class");
  return (
    <span
      data-slot="breadcrumb-ellipsis"
      role="presentation"
      aria-hidden="true"
      class={cn(
        "flex size-5 items-center justify-center [&>svg]:size-4",
        props.class,
      )}
      {...rest}
    >
      <Icon icon={MoreHorizontalCircle01Icon} strokeWidth={2} />
      <span class="sr-only">More</span>
    </span>
  );
}

export {
  Breadcrumb,
  BreadcrumbEllipsis,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
};
