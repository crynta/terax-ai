import type { SettingsPatch_Deserialize } from "@/core/commands";
import { Icon } from "@/ui/Icon";
import { Switch } from "@/ui/switch";
import { UnfoldMoreIcon } from "@hugeicons/core-free-icons";
import { cn } from "@/core/utils";
import { createEffect, For } from "solid-js";
import { SettingRow, useSettings } from "../form";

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
  choices: readonly Choice<T>[];
  onChange: (value: T) => void | Promise<void>;
  class?: string;
}) {
  let select!: HTMLSelectElement;
  let revision = 0;
  const hasValue = () => props.choices.some(([value]) => value === props.value);

  // A select's value must be restored after its option list is reconciled.
  createEffect(
    () => [props.value, props.choices] as const,
    ([value]) => {
      select.value = String(value);
    },
  );
  return (
    <span class="relative inline-flex shrink-0">
      <select
        ref={select}
        aria-label={props.label}
        class={cn(
          "h-8 w-28 appearance-none rounded-3xl border border-transparent bg-input/50 py-1 pl-3 pr-8 text-[12px] outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30",
          props.class,
        )}
        onChange={(event) => {
          const match = props.choices.find(
            ([value]) => String(value) === event.currentTarget.value,
          );
          if (!match) return;
          const changed = ++revision;
          void props.onChange(match[0])?.catch(() => {
            if (changed === revision) select.value = String(props.value);
          });
        }}
      >
        <For
          each={
            hasValue()
              ? props.choices
              : [[props.value, String(props.value)] as const, ...props.choices]
          }
        >
          {([value, label]) => <option value={String(value)}>{label}</option>}
        </For>
      </select>
      <Icon
        icon={UnfoldMoreIcon}
        size={16}
        strokeWidth={2}
        class="pointer-events-none absolute top-1/2 right-3 -translate-y-1/2 text-muted-foreground"
      />
    </span>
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
