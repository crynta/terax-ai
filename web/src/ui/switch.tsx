import { cn } from "@shared/lib/utils";
import { omit } from "solid-js";
import { createCheckControl, type NativeCheckProps } from "./check-control";

type Props = NativeCheckProps & {
  checked?: boolean;
  defaultChecked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  size?: "sm" | "default";
};

export function Switch(props: Props) {
  const rest = omit(
    props,
    "checked",
    "defaultChecked",
    "onCheckedChange",
    "class",
    "ref",
    "size",
  );
  const control = createCheckControl(props);
  const state = () => (control.checked() ? "checked" : "unchecked");
  return (
    <span
      data-slot="switch"
      data-size={props.size ?? "default"}
      data-checked={control.checked() === true ? "" : undefined}
      data-unchecked={control.checked() === true ? undefined : ""}
      data-state={state()}
      data-disabled={props.disabled ? "" : undefined}
      aria-invalid={props["aria-invalid"]}
      class={cn(
        "peer group/switch relative inline-flex shrink-0 items-center rounded-full border-2 transition-all outline-none has-[:focus-visible]:border-ring has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-ring/30 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 data-[size=default]:h-5 data-[size=default]:w-11 data-[size=sm]:h-4 data-[size=sm]:w-7 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40 data-checked:border-primary data-checked:bg-primary data-unchecked:border-transparent data-unchecked:bg-input/90 data-disabled:cursor-not-allowed data-disabled:opacity-50",
        props.class,
      )}
    >
      <span
        data-slot="switch-thumb"
        aria-hidden="true"
        data-checked={control.checked() === true ? "" : undefined}
        data-unchecked={control.checked() === true ? undefined : ""}
        data-state={state()}
        class="pointer-events-none block rounded-full bg-background shadow-sm ring-0 transition-transform not-dark:bg-clip-padding group-data-[size=default]/switch:h-4 group-data-[size=default]/switch:w-6 group-data-[size=sm]/switch:h-3 group-data-[size=sm]/switch:w-4 data-checked:translate-x-[calc(100%-8px)] dark:data-checked:bg-primary-foreground data-unchecked:translate-x-0 dark:data-unchecked:bg-foreground"
      />
      <input
        {...rest}
        type="checkbox"
        role="switch"
        aria-checked={control.checked() === true ? "true" : "false"}
        class="absolute -inset-x-3 -inset-y-2 m-0 h-[calc(100%+1rem)] w-[calc(100%+1.5rem)] cursor-inherit opacity-0"
        ref={[props.ref, (element) => control.setInput(element)]}
        onChange={control.change}
      />
    </span>
  );
}
