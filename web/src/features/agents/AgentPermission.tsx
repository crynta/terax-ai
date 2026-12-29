import { Button } from "@/ui/button";
import { createSignal, type Element, For, onCleanup, Show } from "solid-js";

export type AgentAnswer = {
  label: string;
  variant?: "destructive" | "ghost" | "secondary";
  run(): Promise<unknown>;
};

export function AgentRequest(props: {
  title: Element;
  preview?: string;
  note?: string;
  answers: readonly AgentAnswer[];
  options?: readonly AgentAnswer[];
  /** Ignores answers for this long, so a click meant for what was here before cannot land. */
  guardMs?: number;
  /** When something last moved this request, which starts the guard again. */
  movedAt?: number;
  failure?(error: unknown): string;
}) {
  const [submitted, setSubmitted] = createSignal(false);
  const [error, setError] = createSignal("");
  const shownAt = performance.now();
  let responding = false;
  let retry: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(retry));
  let group!: HTMLFieldSetElement;

  const releaseFocus = (target: string) => {
    if (group.contains(document.activeElement))
      group.closest<HTMLElement>(target)?.focus({ preventScroll: true });
  };
  onCleanup(() => releaseFocus("[data-agent]"));

  const respond = async (answer: AgentAnswer) => {
    if (
      responding ||
      performance.now() - Math.max(shownAt, props.movedAt ?? 0) <
        (props.guardMs ?? 0)
    )
      return;
    responding = true;
    releaseFocus('[role="dialog"], [data-agent]');
    setSubmitted(true);
    setError("");
    try {
      if ((await answer.run()) === false)
        setError("This request has already ended.");
      // An accepted answer can still fail to arrive, and the request then stays.
      else if (props.guardMs)
        retry = setTimeout(() => {
          responding = false;
          setSubmitted(false);
        }, 5000);
    } catch (error) {
      responding = false;
      setSubmitted(false);
      setError(
        props.failure?.(error) ??
          "Could not answer this request. Try again or open the terminal.",
      );
    }
  };

  return (
    <fieldset
      ref={group}
      class="mx-2 mb-2 min-w-0 space-y-1.5 border-l border-border pl-2.5 pb-1"
    >
      <legend class="text-xs font-medium text-foreground">{props.title}</legend>
      <Show when={props.preview}>
        <pre
          // A long command must be scrollable without a pointer.
          tabindex={props.guardMs ? 0 : undefined}
          class="max-h-24 overflow-auto rounded bg-accent p-1.5 font-mono text-[11px] whitespace-pre-wrap wrap-anywhere text-muted-foreground"
        >
          {props.preview}
        </pre>
      </Show>
      <Show when={props.note}>
        <p class="text-[11px] whitespace-pre-line wrap-anywhere text-muted-foreground">
          {props.note}
        </p>
      </Show>
      <Show when={props.answers.length}>
        <div class="flex flex-wrap gap-1">
          <For each={props.answers} keyed={false}>
            {(answer) => (
              <Button
                type="button"
                size="xs"
                variant={answer().variant}
                disabled={submitted()}
                onClick={() => void respond(answer())}
              >
                {answer().label}
              </Button>
            )}
          </For>
        </div>
      </Show>
      <For each={props.options ?? []} keyed={false}>
        {(option) => (
          <Button
            type="button"
            size="xs"
            variant="outline"
            class="h-auto max-w-full justify-start py-1 text-left whitespace-normal wrap-anywhere"
            disabled={submitted()}
            onClick={() => void respond(option())}
          >
            {option().label}
          </Button>
        )}
      </For>
      <Show when={error()}>
        <p role="alert" class="text-[11px] text-destructive">
          {error()}
        </p>
      </Show>
    </fieldset>
  );
}
