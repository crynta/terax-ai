import {
  commands,
  type SettingsPatch_Deserialize,
  type SettingsSnapshot_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { toast } from "@/ui/toast";
import { createContext, type Element, Show, useContext } from "solid-js";

type SettingsForm = {
  readonly prefs: SettingsSnapshot_Serialize;
  update(
    patch: SettingsPatch_Deserialize,
    durable?: boolean,
    report?: ErrorReporter,
  ): Promise<void>;
  updateWithRevision(patch: SettingsPatch_Deserialize): Promise<number>;
  run(action: () => Promise<unknown>, report?: ErrorReporter): Promise<void>;
  submit(action: () => Promise<unknown>, report?: ErrorReporter): void;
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

type ErrorReporter = ((message: string) => void) | null;

async function run<T>(
  action: () => Promise<T>,
  report: ErrorReporter = (message) => toast.error(message),
) {
  try {
    return await action();
  } catch (error) {
    report?.(describeError(error));
    throw error;
  }
}

export function SettingsProvider(props: { children: Element }) {
  const topic = useTopic("settings") as {
    readonly value?: SettingsSnapshot_Serialize;
  };
  const updateWithRevision = (
    patch: SettingsPatch_Deserialize,
    durable?: boolean,
    report?: ErrorReporter,
  ) => run(() => commands.settingsUpdate(patch, durable ?? null), report);
  const value: SettingsForm = {
    get prefs() {
      if (!topic.value) throw new Error("Settings have not loaded");
      return topic.value;
    },
    async update(patch, durable, report) {
      await updateWithRevision(patch, durable, report);
    },
    updateWithRevision,
    run: async (action, report) => {
      await run(action, report);
    },
    submit: (action, report) => void run(action, report).catch(() => {}),
  };
  return (
    <SettingsContext value={value}>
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

export function SettingsError(props: { message: string }) {
  return (
    <Show when={props.message}>
      <p role="alert" class="whitespace-pre-line text-[11px] text-destructive">
        {props.message}
      </p>
    </Show>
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
