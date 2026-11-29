import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Spinner } from "@/ui/spinner";
import {
  Edit02Icon,
  ViewIcon,
  ViewOffSlashIcon,
} from "@hugeicons/core-free-icons";
import type { ProviderInfo } from "@shared/modules/ai/config";
import { createSignal, Show } from "solid-js";
import { RemoveButton } from "./controls";

export function KeyEditor(props: {
  provider?: ProviderInfo;
  masked: string | null;
  save: (value: string) => Promise<void>;
  clear?: () => void;
  busy?: boolean;
}) {
  const [editing, setEditing] = createSignal(false);
  const [value, setValue] = createSignal("");
  const [reveal, setReveal] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal("");

  const reset = () => {
    setValue("");
    setReveal(false);
    setError("");
    setEditing(false);
  };
  const submit = async () => {
    const key = value().trim();
    if (saving() || props.busy || !key) return;
    const provider = props.provider;
    if (provider?.keyPrefix && !key.startsWith(provider.keyPrefix)) {
      setError(`${provider.label} keys start with "${provider.keyPrefix}".`);
      return;
    }
    setSaving(true);
    setError("");
    try {
      await props.save(key);
      reset();
    } catch (cause) {
      setError(`Failed to save: ${String(cause)}`);
    } finally {
      setSaving(false);
    }
  };

  return (
    <Show
      when={!props.masked || editing()}
      fallback={
        <div class="flex flex-1 items-center gap-1.5">
          <code class="flex-1 truncate rounded bg-muted/40 px-2 py-1 font-mono text-[11px] text-muted-foreground">
            {props.masked}
          </code>
          <Show when={props.provider}>
            <Button
              size="icon"
              variant="ghost"
              aria-label="Replace key"
              title="Replace"
              class="size-7"
              disabled={props.busy}
              onClick={() => setEditing(true)}
            >
              <Icon icon={Edit02Icon} size={12} strokeWidth={1.75} />
            </Button>
          </Show>
          <Show when={props.clear}>
            {(clear) => (
              <RemoveButton
                label="Remove key"
                onClick={clear()}
                disabled={props.busy}
              />
            )}
          </Show>
        </div>
      }
    >
      <div class="flex flex-1 flex-col gap-1.5">
        <div class="flex gap-1.5">
          <div class="relative flex-1">
            <Input
              aria-label="API key"
              type={reveal() ? "text" : "password"}
              autocomplete="off"
              spellcheck={false}
              placeholder={
                props.provider
                  ? props.provider.keyPrefix
                    ? `${props.provider.keyPrefix}…`
                    : "Paste API key"
                  : "Optional — leave empty for unauthenticated endpoints"
              }
              value={value()}
              disabled={saving() || props.busy}
              class={
                props.provider
                  ? "h-8 pr-7 font-mono text-[11.5px]"
                  : "h-8 font-mono text-[11.5px]"
              }
              onInput={(event) => {
                setValue(event.currentTarget.value);
                setError("");
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  void submit();
                } else if (event.key === "Escape" && editing()) {
                  reset();
                }
              }}
            />
            <Show when={props.provider}>
              <button
                type="button"
                aria-label={reveal() ? "Hide key" : "Show key"}
                class="absolute top-1/2 right-2 -translate-y-1/2 text-muted-foreground/60 hover:text-foreground"
                onClick={() => setReveal((visible) => !visible)}
              >
                <Icon
                  icon={reveal() ? ViewOffSlashIcon : ViewIcon}
                  size={12}
                  strokeWidth={1.75}
                />
              </button>
            </Show>
          </div>
          <Button
            size="sm"
            onClick={() => void submit()}
            disabled={saving() || props.busy || !value().trim()}
            class="h-8 gap-1 px-3 text-[11px]"
          >
            <Show when={saving()}>
              <Spinner class="size-3" />
            </Show>
            Save
          </Button>
        </div>
        <Show when={error()}>
          <p role="alert" class="text-[10.5px] text-destructive">
            {error()}
          </p>
        </Show>
      </div>
    </Show>
  );
}
