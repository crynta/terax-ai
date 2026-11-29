import { Icon } from "@/ui/Icon";
import { MinusSignIcon, Tick02Icon } from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import { omit, Show } from "solid-js";
import {
  type CheckedState,
  createCheckControl,
  type NativeCheckProps,
} from "./check-control";

type Props = NativeCheckProps & {
  checked?: CheckedState;
  defaultChecked?: CheckedState;
  onCheckedChange?: (checked: boolean) => void;
};

export function Checkbox(props: Props) {
  const rest = omit(
    props,
    "checked",
    "defaultChecked",
    "onCheckedChange",
    "class",
    "ref",
  );
  const control = createCheckControl(props);
  const state = () =>
    control.checked() === "indeterminate"
      ? "indeterminate"
      : control.checked()
        ? "checked"
        : "unchecked";
  return (
    <span
      data-slot="checkbox"
      data-state={state()}
      data-disabled={props.disabled ? "" : undefined}
      aria-invalid={props["aria-invalid"]}
      class={cn(
        "group peer relative flex size-4 shrink-0 items-center justify-center rounded-[5px] border border-transparent bg-input/90 transition-shadow outline-none group-has-disabled/field:opacity-50 has-[:focus-visible]:border-ring has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-ring/30 data-disabled:cursor-not-allowed data-disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 aria-invalid:data-[state=checked]:border-primary dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40 data-[state=checked]:border-primary data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground dark:data-[state=checked]:bg-primary data-[state=indeterminate]:border-primary data-[state=indeterminate]:bg-primary data-[state=indeterminate]:text-primary-foreground dark:data-[state=indeterminate]:bg-primary",
        props.class,
      )}
    >
      <Show when={control.checked()}>
        <span
          aria-hidden="true"
          data-slot="checkbox-indicator"
          class="grid place-content-center text-current transition-none [&>svg]:size-3.5"
        >
          <Icon
            icon={Tick02Icon}
            strokeWidth={2}
            class="hidden group-data-[state=checked]:block"
          />
          <Icon
            icon={MinusSignIcon}
            strokeWidth={2.5}
            class="hidden group-data-[state=indeterminate]:block"
          />
        </span>
      </Show>
      <input
        {...rest}
        type="checkbox"
        class="absolute -inset-x-3 -inset-y-2 m-0 h-[calc(100%+1rem)] w-[calc(100%+1.5rem)] cursor-inherit opacity-0"
        ref={[props.ref, (element) => control.setInput(element)]}
        onChange={control.change}
      />
    </span>
  );
}
