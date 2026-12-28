import type {
  Settings_Serialize,
  SettingsPatch_Deserialize,
} from "@/core/commands";
import { Select, type SelectOption } from "@/ui/select";
import { Switch } from "@/ui/switch";
import { cn } from "@/core/utils";
import { createEffect, createSignal } from "solid-js";
import { settingEntry, type SettingId } from "../catalog";
import { SettingRow, useSettings } from "../form";

type ToggleField = {
  [K in keyof SettingsPatch_Deserialize]-?: NonNullable<
    SettingsPatch_Deserialize[K]
  > extends boolean
    ? K
    : never;
}[keyof SettingsPatch_Deserialize];

export function ToggleRow(props: {
  field: ToggleField & SettingId;
  description?: string;
  disabled?: boolean;
}) {
  const settings = useSettings();
  return (
    <SettingRow setting={props.field} description={props.description}>
      <Switch
        aria-label={settingEntry(props.field).label}
        checked={settings.prefs[props.field]}
        disabled={props.disabled}
        onCheckedChange={(value) =>
          void settings.update({ [props.field]: value }).catch(() => {})
        }
      />
    </SettingRow>
  );
}

type SelectField = {
  [K in SettingId & keyof Settings_Serialize]: NonNullable<
    Settings_Serialize[K]
  > extends string | number
    ? K
    : never;
}[SettingId & keyof Settings_Serialize];

/** A choice that is stored under the name of its row. */
export function SelectRow<
  K extends SelectField,
  T extends NonNullable<Settings_Serialize[K]> & (string | number),
>(props: {
  field: K;
  choices: readonly Choice<T>[] | readonly SelectOption<T>[];
  /** Used while the stored value is empty. */
  fallback?: T;
  description?: string;
  class?: string;
}) {
  const settings = useSettings();
  return (
    <SettingRow setting={props.field} description={props.description}>
      <PreferenceSelect<T>
        class={props.class}
        label={settingEntry(props.field).label}
        value={(settings.prefs[props.field] ?? props.fallback) as T}
        choices={props.choices}
        onChange={(value) => settings.update({ [props.field]: value })}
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
  const [pending, setPending] = createSignal<{ value: T }>();
  let revision = 0;
  let acknowledged = 0;
  createEffect(
    () => props.value,
    (saved) => {
      if (acknowledged === revision)
        setPending((current) =>
          current?.value === saved ? undefined : current,
        );
    },
  );

  async function change(value: T) {
    const request = ++revision;
    setPending({ value });
    try {
      await props.onChange(value);
      if (request !== revision) return;
      acknowledged = request;
      if (props.value === value) setPending(undefined);
    } catch {
      if (request === revision) setPending(undefined);
    }
  }
  return (
    <Select<T>
      label={props.label}
      value={pending()?.value ?? props.value}
      options={props.choices.map((choice) =>
        "value" in choice ? choice : { value: choice[0], label: choice[1] },
      )}
      class={cn("w-44 text-[12px]", props.class)}
      itemClass={props.itemClass ?? "text-[12px]"}
      onChange={change}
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
        "h-8 w-44 rounded-3xl border border-transparent bg-input/50 px-3 text-[12px] outline-none transition-[color,box-shadow] placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30",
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
