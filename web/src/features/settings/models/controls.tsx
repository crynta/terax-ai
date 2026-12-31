import { commands } from "@/core/commands";
import { DropdownMenu } from "@/ui/menu-popup";
import { Badge } from "@/ui/badge";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import {
  ArrowDown01Icon,
  Cancel01Icon,
  CheckmarkCircle02Icon,
} from "@hugeicons/core-free-icons";
import {
  createEffect,
  createSignal,
  type Element,
  Show,
  untrack,
} from "solid-js";

export const cardClass =
  "flex flex-col gap-2 rounded-lg border border-border/60 bg-card/60 px-3 py-2.5";

/** A menu in the control column of a row, as wide as the selects. */
export const pickerClass =
  "h-8 w-56 justify-between gap-2 rounded-3xl border-transparent bg-input/50 px-3 text-[12px] dark:bg-input/50";

export function FieldRow(props: { label: string; children: Element }) {
  return (
    <div class="flex items-center gap-3">
      <span class="w-16 shrink-0 text-[11px] tracking-tight text-muted-foreground">
        {props.label}
      </span>
      <div class="flex flex-1 items-center">{props.children}</div>
    </div>
  );
}

export function ModelMenu(props: {
  label: string;
  summary: Element;
  disabled?: boolean;
  align?: "start" | "end";
  class?: string;
  triggerClass?: string;
  /** Without the arrow. */
  bare?: boolean;
  children: () => Element;
}) {
  return (
    <DropdownMenu
      label={props.label}
      align={props.align}
      class={props.class ?? "[--menu-content-min-width:17.5rem] p-1"}
      trigger={(trigger) => (
        <Button
          aria-label={props.label}
          aria-haspopup="menu"
          aria-controls={trigger.open() ? trigger.id : undefined}
          aria-expanded={trigger.open() ? "true" : "false"}
          variant="outline"
          disabled={props.disabled}
          class={
            props.triggerClass ??
            "h-8 flex-1 justify-between gap-2 px-2.5 text-[12px] md:text-[12px]"
          }
          id={trigger.triggerId}
          onKeyDown={trigger.onKeyDown}
          onClick={trigger.toggle}
        >
          {props.summary}
          <Show when={!props.bare}>
            <Icon
              icon={ArrowDown01Icon}
              size={11}
              strokeWidth={2}
              class="opacity-70"
            />
          </Show>
        </Button>
      )}
    >
      {props.children}
    </DropdownMenu>
  );
}

export function Connected() {
  return (
    <Badge
      variant="outline"
      class="ml-1 h-4 gap-1 border-border/60 bg-muted/40 px-1.5 text-[10px] font-normal text-muted-foreground"
    >
      <Icon icon={CheckmarkCircle02Icon} size={9} strokeWidth={2} />
      Connected
    </Badge>
  );
}

export function RemoveButton(props: {
  label: string;
  onClick: () => void;
  class?: string;
  disabled?: boolean;
}) {
  return (
    <Button
      size="icon"
      variant="ghost"
      title={props.label}
      aria-label={props.label}
      onClick={props.onClick}
      disabled={props.disabled}
      class={`size-7 text-muted-foreground hover:text-destructive ${props.class ?? ""}`}
    >
      <Icon icon={Cancel01Icon} size={12} strokeWidth={1.75} />
    </Button>
  );
}

export function ModelInput(props: {
  label: string;
  value: string;
  placeholder: string;
  save: (value: string) => Promise<void>;
  class?: string;
  onDraft?: (value: string) => void;
  numeric?: boolean;
}) {
  const [draft, setDraft] = createSignal(untrack(() => props.value));
  let revision = 0;
  let editing = false;
  const change = (value: string) => {
    setDraft(value);
    props.onDraft?.(value);
  };
  createEffect(
    () => props.value,
    (value) => {
      if (!editing) change(value);
    },
  );
  return (
    <Input
      aria-label={props.label}
      value={draft()}
      onInput={(event) => {
        editing = true;
        revision++;
        change(event.currentTarget.value);
      }}
      onBlur={(event) => {
        const changed = ++revision;
        const value = event.currentTarget.value.trim();
        editing = false;
        change(value);
        if (value === props.value) return;
        void props.save(value).catch(() => {
          if (changed === revision) change(props.value);
        });
      }}
      placeholder={props.placeholder}
      spellcheck={false}
      inputmode={props.numeric ? "numeric" : undefined}
      class={props.class ?? "h-8 font-mono text-[12px] md:text-[12px]"}
    />
  );
}

export function useEndpointTest() {
  const [status, setStatus] = createSignal<"idle" | "testing" | "ok" | "fail">(
    "idle",
  );
  const [code, setCode] = createSignal<number | null>(null);
  return {
    status,
    code,
    async run(value: string, apiKeyAccount?: string | null) {
      if (status() === "testing") return;
      setStatus("testing");
      setCode(null);
      try {
        const httpStatus = await commands.lmPing(
          value.trim(),
          apiKeyAccount ?? null,
        );
        setCode(httpStatus);
        setStatus(httpStatus >= 200 && httpStatus < 300 ? "ok" : "fail");
      } catch {
        setStatus("fail");
      }
    },
  };
}

export function EndpointTestStatus(props: {
  test: ReturnType<typeof useEndpointTest>;
}) {
  const message = () => {
    const state = props.test.status();
    if (state === "testing") return "Testing";
    if (state === "ok") return "The server answered.";
    const httpStatus = props.test.code();
    if (httpStatus === 401 || httpStatus === 403) {
      return `Authentication failed (HTTP ${httpStatus}) — check the API key.`;
    }
    if (httpStatus !== null && httpStatus > 0) {
      return `Server answered HTTP ${httpStatus} — check the base URL path (usually ends in /v1).`;
    }
    return "Could not reach the server.";
  };
  return (
    <Show when={props.test.status() !== "idle"}>
      <span
        role="status"
        class={`flex items-center gap-1 text-[10.5px] ${props.test.status() === "fail" ? "text-destructive/80" : "text-muted-foreground"}`}
      >
        <Show when={props.test.status() === "ok"}>
          <Icon icon={CheckmarkCircle02Icon} size={11} strokeWidth={2} />
        </Show>
        {message()}
      </span>
    </Show>
  );
}

export function EndpointUrl(props: {
  value: string;
  placeholder: string;
  apiKeyAccount?: string;
  save: (value: string) => Promise<void>;
  test: ReturnType<typeof useEndpointTest>;
}) {
  const [draft, setDraft] = createSignal(untrack(() => props.value));
  return (
    <FieldRow label="Base URL">
      <div class="flex flex-1 gap-1.5">
        <ModelInput
          label="Base URL"
          value={props.value}
          placeholder={props.placeholder}
          save={props.save}
          onDraft={setDraft}
          class="h-8 flex-1 font-mono text-[12px] md:text-[12px]"
        />
        <Button
          size="sm"
          variant="outline"
          disabled={!draft().trim() || props.test.status() === "testing"}
          onClick={() => void props.test.run(draft(), props.apiKeyAccount)}
          class="h-8 px-3 text-[11px]"
        >
          Test
        </Button>
      </div>
    </FieldRow>
  );
}
