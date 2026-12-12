import {
  commands,
  type HookDecision_Deserialize,
  type PendingPermission,
} from "@/core/commands";
import { Button } from "@/ui/button";
import { createSignal, For, Show } from "solid-js";

export function AgentPermission(props: { permission: PendingPermission }) {
  const [submitted, setSubmitted] = createSignal(false);
  const [error, setError] = createSignal("");
  let responding = false;
  let group!: HTMLFieldSetElement;

  const respond = async (decision: HookDecision_Deserialize) => {
    const requestId = props.permission.requestId;
    if (requestId == null || responding) return;
    responding = true;
    if (group.contains(document.activeElement)) {
      group
        .closest<HTMLElement>('[role="dialog"]')
        ?.focus({ preventScroll: true });
    }
    setSubmitted(true);
    setError("");
    try {
      const accepted = await commands.agentDecisionRespond(requestId, decision);
      if (!accepted) setError("This request has already ended.");
    } catch {
      responding = false;
      setSubmitted(false);
      setError(
        "Could not answer this request. Try again or open the terminal.",
      );
    }
  };

  return (
    <fieldset
      ref={group}
      class="mx-2 mb-2 min-w-0 space-y-1.5 border-l border-border pl-2.5 pb-1"
    >
      <legend class="text-xs font-medium text-foreground">
        {props.permission.tool} needs approval
      </legend>
      <Show when={props.permission.inputPreview}>
        <pre class="max-h-24 overflow-auto rounded bg-accent p-1.5 font-mono text-[11px] whitespace-pre-wrap wrap-anywhere text-muted-foreground">
          {props.permission.inputPreview}
        </pre>
      </Show>
      <Show
        when={props.permission.requestId != null}
        fallback={
          <p class="text-[11px] text-muted-foreground">
            Respond in the terminal.
          </p>
        }
      >
        <div class="flex flex-wrap gap-1">
          <Button
            type="button"
            size="xs"
            disabled={submitted()}
            onClick={() => void respond({ behavior: "allow" })}
          >
            Allow once
          </Button>
          <Button
            type="button"
            variant="destructive"
            size="xs"
            disabled={submitted()}
            onClick={() => void respond({ behavior: "deny" })}
          >
            Deny
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={submitted()}
            onClick={() => void respond({ behavior: "ask" })}
          >
            Ask in terminal
          </Button>
        </div>
        <For each={props.permission.suggestions} keyed={false}>
          {(suggestion, index) => (
            <Button
              type="button"
              size="xs"
              variant="outline"
              class="h-auto max-w-full justify-start py-1 text-left whitespace-normal wrap-anywhere"
              disabled={submitted()}
              onClick={() =>
                void respond({ behavior: "allow", remember: index })
              }
            >
              {suggestion().label}
            </Button>
          )}
        </For>
      </Show>
      <Show when={error()}>
        <p role="alert" class="text-[11px] text-destructive">
          {error()}
        </p>
      </Show>
    </fieldset>
  );
}
