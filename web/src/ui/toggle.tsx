import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { cva, type VariantProps } from "class-variance-authority";
import { createSignal, omit, untrack } from "solid-js";

const toggleVariants = cva(
  "group/toggle inline-flex items-center justify-center gap-1 rounded-3xl text-sm font-medium whitespace-nowrap transition-colors outline-none hover:bg-muted hover:text-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/30 disabled:pointer-events-none disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-destructive/20 aria-pressed:bg-muted dark:aria-invalid:ring-destructive/40 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        default: "bg-transparent",
        outline: "border border-input bg-transparent hover:bg-muted",
      },
      size: {
        default:
          "h-9 min-w-9 px-3 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5",
        sm: "h-8 min-w-8 px-3 has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2",
        lg: "h-10 min-w-10 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Toggle(
  props: JSX.IntrinsicElements["button"] &
    VariantProps<typeof toggleVariants> & {
      pressed?: boolean;
      defaultPressed?: boolean;
      onPressedChange?: (pressed: boolean) => void;
    },
) {
  const rest = omit(
    props,
    "class",
    "variant",
    "size",
    "pressed",
    "defaultPressed",
    "onPressedChange",
    "onClick",
  );
  const [local, setLocal] = createSignal(
    untrack(() => props.defaultPressed ?? false),
  );
  const pressed = () => props.pressed ?? local();

  return (
    <button
      type="button"
      data-slot="toggle"
      aria-pressed={pressed() ? "true" : "false"}
      data-state={pressed() ? "on" : "off"}
      class={cn(
        toggleVariants({
          variant: props.variant,
          size: props.size,
          class: props.class,
        }),
      )}
      {...rest}
      onClick={(event) => {
        const handler = props.onClick;
        if (typeof handler === "function") handler(event);
        else handler?.[0](handler[1], event);
        if (event.defaultPrevented || props.disabled) return;
        const next = !pressed();
        if (props.pressed === undefined) setLocal(next);
        props.onPressedChange?.(next);
      }}
    />
  );
}

export { Toggle, toggleVariants };
