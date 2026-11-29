import {
  commands,
  type Settings_Serialize,
  type SettingsPatch_Deserialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import {
  createContext,
  createSignal,
  type Element,
  Show,
  useContext,
} from "solid-js";

type SettingsForm = {
  readonly prefs: Settings_Serialize;
  update(patch: SettingsPatch_Deserialize, durable?: boolean): Promise<void>;
  run(action: () => Promise<unknown>): Promise<void>;
};

const SettingsContext = createContext<SettingsForm>();

export function useSettings() {
  return useContext(SettingsContext);
}

export function describeError(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (error && typeof error === "object") {
    const fields = Object.entries(error).filter(
      ([, value]) => typeof value === "string",
    );
    if (fields.length)
      return fields.map(([key, value]) => `${key}: ${value}`).join("\n");
  }
  return String(error);
}

export function SettingsProvider(props: { children: Element }) {
  const topic = useTopic("settings") as { readonly value?: Settings_Serialize };
  const [error, setError] = createSignal("");
  const value: SettingsForm = {
    get prefs() {
      if (!topic.value) throw new Error("Settings have not loaded");
      return topic.value;
    },
    async update(patch, durable) {
      setError("");
      try {
        await commands.settingsUpdate(patch, durable ?? null);
      } catch (err) {
        setError(describeError(err));
        throw err;
      }
    },
    async run(action) {
      setError("");
      try {
        await action();
      } catch (err) {
        setError(describeError(err));
      }
    },
  };
  return (
    <SettingsContext value={value}>
      <Show when={error()}>
        <p
          role="alert"
          class="mb-3 whitespace-pre-line rounded-lg border border-destructive/30 px-3 py-2 text-[12px] text-destructive"
        >
          {error()}
        </p>
      </Show>
      <Show
        when={topic.value}
        fallback={
          <p role="status" class="text-[12px] text-muted-foreground">
            Loading settings…
          </p>
        }
      >
        {props.children}
      </Show>
    </SettingsContext>
  );
}

export function SectionHeader(props: { title: string; description?: string }) {
  return (
    <div class="flex flex-col gap-1">
      <h1 class="text-[18px] font-semibold tracking-tight">{props.title}</h1>
      <Show when={props.description}>
        <p class="text-[12px] text-muted-foreground">{props.description}</p>
      </Show>
    </div>
  );
}

export function SettingGroup(props: { title?: string; children: Element }) {
  return (
    <section class="flex flex-col gap-2">
      <Show when={props.title}>
        <h2 class="text-[11px] font-medium tracking-tight text-muted-foreground">
          {props.title}
        </h2>
      </Show>
      {props.children}
    </section>
  );
}

export function SettingRow(props: {
  label: Element;
  description?: string;
  children: Element;
  class?: string;
}) {
  return (
    <div
      class={[
        "flex items-start justify-between gap-4 rounded-lg border border-border/60 bg-card/60 px-3 py-2.5",
        props.class,
      ]}
    >
      <div class="flex min-w-0 flex-col gap-0.5">
        <span class="text-[12.5px] font-medium">{props.label}</span>
        <Show when={props.description}>
          <span class="text-[10.5px] leading-relaxed text-muted-foreground">
            {props.description}
          </span>
        </Show>
      </div>
      <div class="flex shrink-0 items-center">{props.children}</div>
    </div>
  );
}
