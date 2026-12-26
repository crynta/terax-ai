import type { MergeMethod } from "@/core/commands";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { Spinner } from "@/ui/spinner";
import { createSignal, For, onCleanup, Show, untrack } from "solid-js";
import { asProblem, methodName, problemText } from "./lib/words";

export function MergeDialog(props: {
  number: number;
  title: string;
  base: string;
  methods: readonly MergeMethod[];
  merge(method: MergeMethod): Promise<unknown>;
  onDismiss(): void;
}) {
  const [method, setMethod] = createSignal(untrack(() => props.methods[0]));
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string>();
  let alive = true;
  onCleanup(() => {
    alive = false;
  });

  async function merge() {
    if (busy()) return;
    setBusy(true);
    setError(undefined);
    try {
      await props.merge(method());
      if (alive) props.onDismiss();
    } catch (cause) {
      const problem = asProblem(cause);
      const { title, text } = problemText(problem, props.number);
      if (alive)
        setError(
          problem.kind === "moved"
            ? "New commits arrived. Look at them first."
            : (text ?? title),
        );
    } finally {
      if (alive) setBusy(false);
    }
  }

  return (
    <Dialog
      title={`Merge #${props.number} into ${props.base}?`}
      description={props.title}
      onDismiss={() => {
        if (!busy()) props.onDismiss();
      }}
    >
      <Show when={props.methods.length > 1}>
        <div class="gh-methods" role="radiogroup" aria-label="How to merge">
          <For each={props.methods}>
            {(item) => (
              // biome-ignore lint/a11y/useSemanticElements: The whole row is the choice, drawn like our other lists.
              <button
                type="button"
                role="radio"
                aria-checked={method() === item ? "true" : "false"}
                disabled={busy()}
                onClick={() => setMethod(item)}
              >
                <i />
                {methodName[item]}
              </button>
            )}
          </For>
        </div>
      </Show>
      <Show when={error()}>
        {(text) => (
          <p role="alert" class="text-sm text-destructive">
            {text()}
          </p>
        )}
      </Show>
      <div class="flex justify-end gap-2">
        <Button
          variant="ghost"
          disabled={busy()}
          onClick={() => props.onDismiss()}
        >
          Cancel
        </Button>
        <Button disabled={busy()} onClick={() => void merge()}>
          <Show when={busy()}>
            <Spinner class="size-3.5" />
          </Show>
          Merge
        </Button>
      </div>
    </Dialog>
  );
}
