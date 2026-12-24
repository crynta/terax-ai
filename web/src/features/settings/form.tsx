import {
  commands,
  type SettingsPatch_Deserialize,
  type SettingsSnapshot_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { toast } from "@/ui/toast";
import {
  createContext,
  createSignal,
  type Element,
  onSettled,
  Show,
  useContext,
} from "solid-js";
import { settingEntry, type SettingId } from "./catalog";

type SettingsForm = {
  readonly prefs: SettingsSnapshot_Serialize;
  update(
    patch: SettingsPatch_Deserialize,
    durable?: boolean,
    report?: ErrorReporter,
  ): Promise<void>;
  updateWithRevision(
    patch: SettingsPatch_Deserialize,
    durable?: boolean,
    report?: ErrorReporter,
  ): Promise<number>;
  run(action: () => Promise<unknown>, report?: ErrorReporter): Promise<void>;
  submit(action: () => Promise<unknown>, report?: ErrorReporter): void;
  /** A refused write of one of these settings. */
  problem(keys: readonly string[]): string;
  /** Says that a row shows the errors of these settings. */
  claim(keys: readonly string[]): () => void;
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

/** The engine names the settings it refuses. Beside the row that is noise. */
function refusal(error: unknown, keys: readonly string[]) {
  const fields = (error ?? {}) as Record<string, unknown>;
  const own = keys
    .map((key) => fields[key])
    .filter((value) => typeof value === "string");
  return own.join("\n") || describeError(error);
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
  const [problems, setProblems] = createSignal<
    Readonly<Record<string, string>>
  >({});
  const claimed = new Map<string, number>();

  const updateWithRevision = async (
    patch: SettingsPatch_Deserialize,
    durable?: boolean,
    report?: ErrorReporter,
  ) => {
    const keys = Object.keys(patch);
    setProblems((current) =>
      keys.some((key) => key in current)
        ? Object.fromEntries(
            Object.entries(current).filter(([key]) => !keys.includes(key)),
          )
        : current,
    );
    try {
      return await commands.settingsUpdate(patch, durable ?? null);
    } catch (error) {
      const shown = keys.filter((key) => claimed.get(key));
      if (report !== undefined) report?.(refusal(error, keys));
      else if (shown.length)
        setProblems((current) => ({
          ...current,
          ...Object.fromEntries(
            shown.map((key) => [key, refusal(error, [key])]),
          ),
        }));
      else toast.error(describeError(error));
      throw error;
    }
  };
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
    problem: (keys) => {
      const current = problems();
      return keys
        .map((key) => current[key])
        .filter(Boolean)
        .join("\n");
    },
    claim: (keys) => {
      for (const key of keys) claimed.set(key, (claimed.get(key) ?? 0) + 1);
      return () => {
        for (const key of keys) claimed.set(key, (claimed.get(key) ?? 1) - 1);
      };
    },
  };
  return (
    <SettingsContext value={value}>
      <Show when={topic.value} fallback={<LoadingNote />}>
        {props.children}
      </Show>
    </SettingsContext>
  );
}

export function LoadingNote() {
  return (
    <p role="status" class="text-[12px] text-muted-foreground">
      Loading settings…
    </p>
  );
}

export function SettingsError(props: { message: string }) {
  return (
    <Show when={props.message}>
      <p
        role="alert"
        class="whitespace-pre-line break-words text-[11.5px] leading-relaxed text-destructive"
      >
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
        <p class="max-w-[62ch] text-[12.5px] leading-relaxed text-muted-foreground">
          {props.description}
        </p>
      </Show>
    </div>
  );
}

/** Rows of one group share one card. */
export function SettingGroup(props: {
  title?: string;
  setting?: SettingId;
  action?: Element;
  note?: string;
  bare?: boolean;
  children: Element;
}) {
  return (
    <section data-setting={props.setting} class="flex flex-col gap-2">
      <Show when={props.title || props.action}>
        <div class="flex min-h-6 items-center justify-between gap-3 pl-0.5">
          <h2 class="text-[12px] font-medium text-muted-foreground">
            {props.title}
          </h2>
          {props.action}
        </div>
      </Show>
      <Show when={!props.bare} fallback={props.children}>
        <div class="divide-y divide-border/50 rounded-lg border border-border/60 bg-card/60">
          {props.children}
        </div>
      </Show>
      <Show when={props.note}>
        <p class="pl-0.5 text-[11.5px] leading-relaxed text-muted-foreground">
          {props.note}
        </p>
      </Show>
    </section>
  );
}

/**
 * The one row of the settings window: what it is on the left, the control on
 * the right, and what went wrong right below.
 */
export function SettingRow(props: {
  setting?: SettingId;
  label?: Element;
  description?: Element;
  error?: string;
  children?: Element;
  below?: Element;
}) {
  const form = useSettings();
  const entry = () => (props.setting ? settingEntry(props.setting) : undefined);
  const keys = () => (props.setting ? (entry()?.keys ?? [props.setting]) : []);
  const label = () => props.label ?? entry()?.label;
  const description = () => props.description ?? entry()?.text;
  const error = () => props.error || form.problem(keys());
  onSettled(() => form.claim(keys()));
  return (
    <div
      data-setting={props.setting}
      class="flex flex-col gap-2 px-3.5 py-2.5 transition-colors"
    >
      <div class="flex min-h-8 items-center justify-between gap-5">
        <div class="flex min-w-0 flex-col gap-0.5">
          <span class="text-[13px] font-medium">{label()}</span>
          <Show when={description()}>
            <span class="max-w-[60ch] text-[11.5px] leading-relaxed text-muted-foreground">
              {description()}
            </span>
          </Show>
        </div>
        <div class="flex shrink-0 items-center gap-2">{props.children}</div>
      </div>
      {props.below}
      <SettingsError message={error()} />
    </div>
  );
}

/** A row that only tells something. */
export function FactRow(props: {
  setting: SettingId;
  description?: Element;
  children?: Element;
}) {
  return (
    <SettingRow setting={props.setting} description={props.description}>
      <span class="text-[12px] text-muted-foreground tabular-nums">
        {props.children}
      </span>
    </SettingRow>
  );
}
