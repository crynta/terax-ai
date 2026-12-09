import type { SettingsPatch_Deserialize } from "@/core/commands";
import { Select, type SelectOption } from "@/ui/select";
import { Switch } from "@/ui/switch";
import { cn } from "@/core/utils";
import { createEffect } from "solid-js";
import { SettingRow, useSettings } from "../form";
import { optimisticPreference } from "./optimistic";

type ToggleField = {
  [K in keyof SettingsPatch_Deserialize]-?: NonNullable<
    SettingsPatch_Deserialize[K]
  > extends boolean
    ? K
    : never;
}[keyof SettingsPatch_Deserialize];

export function ToggleRow(props: {
  label: string;
  description: string;
  field: ToggleField;
  disabled?: boolean;
}) {
  const settings = useSettings();
  return (
    <SettingRow label={props.label} description={props.description}>
      <Switch
        aria-label={props.label}
        checked={settings.prefs[props.field]}
        disabled={props.disabled}
        onCheckedChange={(value) =>
          void settings.update({ [props.field]: value }).catch(() => {})
        }
      />
    </SettingRow>
  );
}

type Choice<T extends string | number> = readonly [T, string];

export function PreferenceSelect<T extends string | number>(props: {
  label: string;
  value: T;
  choices: readonly Choice<T>[] | readonly SelectOption<T>[];
  onChange: (value: T) => void | Promise<void>;
  class?: string;
  itemClass?: string;
}) {
  const preference = optimisticPreference(() => props.value, props.onChange);
  return (
    <Select<T>
      label={props.label}
      value={preference.value()}
      options={props.choices.map((choice) =>
        "value" in choice ? choice : { value: choice[0], label: choice[1] },
      )}
      class={cn("w-28 text-[12px]", props.class)}
      itemClass={props.itemClass ?? "text-[12px]"}
      onChange={preference.change}
    />
  );
}

export function PreferenceInput(props: {
  label: string;
  value: string;
  onCommit: (value: string) => Promise<void>;
  normalize?: (value: string) => string;
  placeholder?: string;
  class?: string;
  type?: "text" | "number";
  min?: number;
  max?: number;
  step?: number;
}) {
  let input!: HTMLInputElement;
  createEffect(
    () => props.value,
    (value) => {
      input.value = value;
    },
  );

  return (
    <input
      ref={input}
      aria-label={props.label}
      type={props.type ?? "text"}
      min={props.min}
      max={props.max}
      step={props.step}
      placeholder={props.placeholder}
      class={cn(
        "h-8 rounded-md border border-border bg-background px-2.5 text-[12px] outline-none focus:border-foreground/40",
        props.class,
      )}
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
      }}
      onBlur={(event) => {
        const element = event.currentTarget;
        const value = props.normalize?.(element.value) ?? element.value;
        element.value = value;
        if (value !== props.value) {
          void props.onCommit(value).catch(() => {
            if (element.value === value && document.activeElement !== element) {
              element.value = props.value;
            }
          });
        }
      }}
    />
  );
}
