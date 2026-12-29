import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import styles from "./slider.module.css";

type SliderProps = {
  label: string;
  /** The row around it already names it and shows the value. */
  hideLabel?: boolean;
  value: number;
  revision: number;
  min: number;
  max: number;
  step: number;
  formatValue: (value: number) => string;
  onValueChange: (value: number) => Promise<number>;
};

export function Slider(props: SliderProps) {
  const [pending, setPending] = createSignal<{
    value: number;
    revision?: number;
  }>();
  const value = () => pending()?.value ?? props.value;
  const fraction = () => (value() - props.min) / (props.max - props.min || 1);
  let request = 0;
  onCleanup(() => request++);
  createEffect(
    () => {
      const revision = pending()?.revision;
      return revision !== undefined && props.revision >= revision;
    },
    (caughtUp) => {
      if (caughtUp) setPending(undefined);
    },
  );

  const update = (input: HTMLInputElement) => {
    const next = input.valueAsNumber;
    if (next === value()) return;
    const write = ++request;
    setPending({ value: next });
    void props.onValueChange(next).then(
      (revision) => {
        if (request === write) setPending({ value: next, revision });
      },
      () => {
        if (request !== write) return;
        setPending(undefined);
        input.valueAsNumber = props.value;
      },
    );
  };

  return (
    <>
      <Show when={!props.hideLabel}>
        <div class="flex items-center justify-between gap-3 text-muted-foreground">
          <span class="text-[11.5px]">{props.label}</span>
          <span class="tabular-nums text-[11px]">
            {props.formatValue(value())}
          </span>
        </div>
      </Show>
      <input
        type="range"
        data-slot="slider"
        class={styles.slider}
        style={{
          "--slider-fill": `calc(12px + (100% - 24px) * ${fraction()})`,
        }}
        aria-label={props.label}
        aria-valuetext={props.formatValue(value())}
        min={props.min}
        max={props.max}
        step={props.step}
        value={value()}
        onInput={(event) => update(event.currentTarget)}
        onKeyDown={(event) => {
          const input = event.currentTarget;
          const steps = event.shiftKey ? 10 : 1;
          switch (event.key) {
            case "ArrowRight":
            case "ArrowUp":
              input.stepUp(steps);
              break;
            case "ArrowLeft":
            case "ArrowDown":
              input.stepDown(steps);
              break;
            case "PageUp":
              input.stepUp(10);
              break;
            case "PageDown":
              input.stepDown(10);
              break;
            case "Home":
              input.valueAsNumber = props.min;
              break;
            case "End":
              input.valueAsNumber = props.max;
              break;
            default:
              return;
          }
          event.preventDefault();
          update(input);
        }}
      />
    </>
  );
}
