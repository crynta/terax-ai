import { Toggle, type toggleVariants } from "@/ui/toggle";
import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import type { VariantProps } from "class-variance-authority";
import {
  createContext,
  createMemo,
  createSignal,
  omit,
  onSettled,
  untrack,
  useContext,
} from "solid-js";

type Orientation = "horizontal" | "vertical";
type GroupSelection =
  | {
      type: "single";
      value?: string;
      defaultValue?: string;
      onValueChange?: (value: string) => void;
    }
  | {
      type: "multiple";
      value?: string[];
      defaultValue?: string[];
      onValueChange?: (value: string[]) => void;
    };

type GroupProps = JSX.IntrinsicElements["div"] &
  VariantProps<typeof toggleVariants> &
  GroupSelection & {
    disabled?: boolean;
    loop?: boolean;
    rovingFocus?: boolean;
    orientation?: Orientation;
    spacing?: number;
  };

type FocusItem = {
  element: HTMLButtonElement;
  disabled: () => boolean;
  pressed: () => boolean;
  value: () => string;
};

const GroupContext = createContext<{
  props: GroupProps;
  selected: (value: string) => boolean;
  select: (value: string, pressed: boolean) => void;
  setCurrent: (element: HTMLButtonElement) => void;
  register: (item: FocusItem) => () => void;
  tabStop: () => HTMLButtonElement | undefined;
}>();

export function ToggleGroup(props: GroupProps) {
  const rest = omit(
    props,
    "class",
    "type",
    "value",
    "defaultValue",
    "onValueChange",
    "variant",
    "size",
    "disabled",
    "loop",
    "rovingFocus",
    "orientation",
    "spacing",
    "children",
    "onKeyDown",
    "style",
  );
  const [local, setLocal] = createSignal<string | string[]>(
    untrack(() => props.defaultValue ?? (props.type === "single" ? "" : [])),
  );
  const value = () => props.value ?? local();
  const [current, setCurrent] = createSignal<HTMLButtonElement>();
  const [items, setItems] = createSignal<FocusItem[]>([]);
  const enabledItems = createMemo(() =>
    items().filter((item) => !item.disabled()),
  );
  const tabStop = createMemo(() => {
    const enabled = enabledItems();
    const focused = enabled.find((item) => item.element === current());
    return (focused ?? enabled.find((item) => item.pressed()) ?? enabled[0])
      ?.element;
  });
  const orientation = () => props.orientation ?? "horizontal";
  const spacing = () => props.spacing ?? 0;
  const context = {
    props,
    setCurrent,
    tabStop,
    register(item: FocusItem) {
      setItems((previous) => [...previous, item]);
      return () =>
        setItems((previous) =>
          previous.filter((candidate) => candidate !== item),
        );
    },
    selected(name: string) {
      const selection = value();
      return Array.isArray(selection)
        ? selection.includes(name)
        : selection === name;
    },
    select(name: string, pressed: boolean) {
      if (props.type === "single") {
        const next = pressed ? name : "";
        if (props.value === undefined) setLocal(next);
        props.onValueChange?.(next);
      } else {
        const selection = value();
        const values = Array.isArray(selection) ? selection : [];
        const next = pressed
          ? [...values, name]
          : values.filter((item) => item !== name);
        if (props.value === undefined) setLocal(next);
        props.onValueChange?.(next);
      }
    },
  };

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: The group delegates navigation to its focusable children.
    // biome-ignore lint/a11y/useAriaPropsSupportedByRole: Only the radiogroup receives aria-orientation.
    <div
      data-slot="toggle-group"
      role={props.type === "single" ? "radiogroup" : "group"}
      aria-orientation={props.type === "single" ? orientation() : undefined}
      data-variant={props.variant ?? undefined}
      data-size={props.size ?? undefined}
      data-spacing={spacing()}
      data-orientation={orientation()}
      style={
        typeof props.style === "string"
          ? `--gap:${spacing()};${props.style}`
          : { "--gap": spacing(), ...props.style }
      }
      class={cn(
        "group/toggle-group flex w-fit flex-row items-center gap-[--spacing(var(--gap))] data-[spacing=0]:data-[variant=outline]:rounded-3xl data-vertical:flex-col data-vertical:items-stretch",
        props.class,
      )}
      {...rest}
      onKeyDown={(event) => {
        const handler = props.onKeyDown;
        if (typeof handler === "function") handler(event);
        else handler?.[0](handler[1], event);
        const root = event.currentTarget;
        if (
          event.defaultPrevented ||
          props.rovingFocus === false ||
          event.target.closest('[data-slot="toggle-group"]') !== root
        )
          return;
        const horizontal = orientation() === "horizontal";
        const rtl = horizontal && getComputedStyle(root).direction === "rtl";
        const previous = horizontal
          ? rtl
            ? "ArrowRight"
            : "ArrowLeft"
          : "ArrowUp";
        const next = horizontal
          ? rtl
            ? "ArrowLeft"
            : "ArrowRight"
          : "ArrowDown";
        if (![previous, next, "Home", "End"].includes(event.key)) return;

        const items = [
          ...root.querySelectorAll<HTMLButtonElement>(
            'button[data-slot="toggle-group-item"]:not(:disabled)',
          ),
        ].filter((item) => item.closest('[data-slot="toggle-group"]') === root);
        if (!items.length || !(event.target instanceof HTMLButtonElement))
          return;
        const index = items.indexOf(event.target);
        let target =
          event.key === "Home"
            ? 0
            : event.key === "End"
              ? items.length - 1
              : index + (event.key === next ? 1 : -1);
        if (props.loop !== false)
          target = (target + items.length) % items.length;
        event.preventDefault();
        const destination = items[target];
        if (!destination) return;
        destination.focus();
        if (
          props.type === "single" &&
          (event.key === previous || event.key === next) &&
          !root.closest('[role="toolbar"]')
        ) {
          const item = enabledItems().find(
            ({ element }) => element === destination,
          );
          if (item && !item.pressed()) context.select(item.value(), true);
        }
      }}
    >
      <GroupContext value={context}>{props.children}</GroupContext>
    </div>
  );
}

type ItemProps = Omit<JSX.IntrinsicElements["button"], "value"> &
  VariantProps<typeof toggleVariants> & {
    value: string;
  };

export function ToggleGroupItem(props: ItemProps) {
  const group = useContext(GroupContext);
  const rest = omit(
    props,
    "class",
    "value",
    "variant",
    "size",
    "disabled",
    "onFocus",
    "ref",
  );
  const [element, setElement] = createSignal<HTMLButtonElement>();
  const variant = () => group.props.variant || props.variant || "default";
  const size = () => group.props.size || props.size || "default";
  const disabled = () => !!group.props.disabled || !!props.disabled;
  const single = () => group.props.type === "single";
  const pressed = () => group.selected(props.value);
  const tabIndex = () => {
    if (group.props.rovingFocus === false) return props.tabindex;
    return element() && element() === group.tabStop() ? 0 : -1;
  };
  onSettled(() => {
    const item = element();
    if (item)
      return group.register({
        element: item,
        disabled,
        pressed,
        value: () => props.value,
      });
  });

  return (
    <Toggle
      {...rest}
      ref={[props.ref, (item) => setElement(item)]}
      data-slot="toggle-group-item"
      data-variant={variant()}
      data-size={size()}
      data-spacing={group.props.spacing ?? 0}
      role={single() ? "radio" : undefined}
      aria-checked={single() ? (pressed() ? "true" : "false") : undefined}
      aria-pressed={single() ? undefined : pressed() ? "true" : "false"}
      pressed={pressed()}
      disabled={disabled()}
      tabindex={tabIndex()}
      onPressedChange={(next) => group.select(props.value, next)}
      onFocus={(event) => {
        group.setCurrent(event.currentTarget);
        const handler = props.onFocus;
        if (typeof handler === "function") handler(event);
        else handler?.[0](handler[1], event);
      }}
      variant={variant()}
      size={size()}
      class={cn(
        "shrink-0 group-data-[spacing=0]/toggle-group:rounded-none group-data-[spacing=0]/toggle-group:px-3 group-data-[spacing=0]/toggle-group:shadow-none focus:z-10 focus-visible:z-10 group-data-[spacing=0]/toggle-group:has-data-[icon=inline-end]:pr-2.5 group-data-[spacing=0]/toggle-group:has-data-[icon=inline-start]:pl-2.5 group-data-horizontal/toggle-group:data-[spacing=0]:first:rounded-l-3xl group-data-vertical/toggle-group:data-[spacing=0]:first:rounded-t-3xl group-data-horizontal/toggle-group:data-[spacing=0]:last:rounded-r-3xl group-data-vertical/toggle-group:data-[spacing=0]:last:rounded-b-3xl data-[state=on]:bg-muted group-data-horizontal/toggle-group:data-[spacing=0]:data-[variant=outline]:border-l-0 group-data-vertical/toggle-group:data-[spacing=0]:data-[variant=outline]:border-t-0 group-data-horizontal/toggle-group:data-[spacing=0]:data-[variant=outline]:first:border-l group-data-vertical/toggle-group:data-[spacing=0]:data-[variant=outline]:first:border-t",
        props.class,
      )}
    />
  );
}
