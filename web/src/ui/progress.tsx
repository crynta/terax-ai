import { cn } from "@shared/lib/utils";
import type { JSX } from "@solidjs/web";
import { omit } from "solid-js";

export function Progress(
  props: JSX.IntrinsicElements["div"] & {
    value?: number | null;
    max?: number;
    getValueLabel?: (value: number, max: number) => string;
  },
) {
  const rest = omit(props, "class", "value", "max", "getValueLabel");
  const max = () => {
    const limit = props.max ?? 100;
    return Number.isFinite(limit) && limit > 0 ? limit : 100;
  };
  const value = () => {
    const value = props.value;
    return value != null && value >= 0 && value <= max() ? value : undefined;
  };
  const percent = () => ((value() ?? 0) / max()) * 100;
  const state = () =>
    value() === undefined
      ? "indeterminate"
      : value() === max()
        ? "complete"
        : "loading";

  const label = () => {
    const current = value();
    if (current !== undefined) {
      return (
        props.getValueLabel?.(current, max()) ?? `${Math.round(percent())}%`
      );
    }
  };

  return (
    <div
      data-slot="progress"
      data-state={state()}
      data-value={value()}
      data-max={max()}
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={max()}
      aria-valuenow={value()}
      aria-valuetext={label()}
      class={cn(
        "relative flex h-3 w-full items-center overflow-x-hidden rounded-full bg-muted",
        props.class,
      )}
      {...rest}
    >
      <div
        data-slot="progress-indicator"
        data-state={state()}
        data-value={value()}
        data-max={max()}
        class="size-full flex-1 bg-primary/90 transition-all"
        style={{ transform: `translateX(-${100 - percent()}%)` }}
      />
    </div>
  );
}
