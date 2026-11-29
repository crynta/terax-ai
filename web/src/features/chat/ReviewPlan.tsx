import type { QueuedEdit_Serialize } from "@/core/commands";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { ArrowDown01Icon, FileEditIcon } from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import { diffLines } from "diff";
import { createMemo, createSignal, For, Show } from "solid-js";
import { basename } from "./turnView";

export function ReviewPlan(props: {
  edits: QueuedEdit_Serialize[];
  busy: boolean;
  error?: string;
  onDismiss: () => void;
  onDecision: (edits: QueuedEdit_Serialize[], accept: boolean) => void;
  onOpen?: (edit: QueuedEdit_Serialize) => void;
}) {
  return (
    <section
      aria-label="Plan review"
      class="absolute inset-0 z-10 flex flex-col bg-background/95"
    >
      <div class="flex items-center justify-between gap-2 border-b border-border/40 px-3 py-2">
        <div class="flex flex-col">
          <span class="text-[13px] font-semibold tracking-tight">
            Plan review
          </span>
          <span class="text-[10.5px] text-muted-foreground">
            {props.edits.length} pending{" "}
            {props.edits.length === 1 ? "change" : "changes"}
          </span>
        </div>
        <div class="flex items-center gap-1">
          <Button
            type="button"
            size="xs"
            variant="ghost"
            disabled={props.busy || props.edits.length === 0}
            onClick={() => props.onDecision(props.edits, false)}
          >
            Discard all
          </Button>
          <Button
            type="button"
            size="xs"
            disabled={props.busy || props.edits.length === 0}
            onClick={() => props.onDecision(props.edits, true)}
          >
            Apply {props.edits.length}
          </Button>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            onClick={props.onDismiss}
          >
            Back
          </Button>
        </div>
      </div>
      <Show when={props.error}>
        <p
          role="alert"
          class="m-3 whitespace-pre-wrap wrap-anywhere rounded-md border border-destructive/40 bg-destructive/10 p-2 text-xs text-destructive"
        >
          {props.error}
        </p>
      </Show>
      <ul class="flex flex-1 flex-col gap-1.5 overflow-auto p-3">
        <For each={props.edits} keyed={(edit) => edit.id}>
          {(edit) => (
            <li class="rounded-md border border-border/50 bg-card">
              <div class="flex items-start gap-2 p-2">
                <Icon
                  icon={FileEditIcon}
                  size={13}
                  class="mt-0.5 shrink-0 text-muted-foreground"
                />
                <div class="min-w-0 flex-1 font-mono">
                  <div class="truncate text-[11.5px]">
                    {basename(edit().path)}
                  </div>
                  <div
                    class="truncate text-[10px] text-muted-foreground"
                    title={edit().path}
                  >
                    {edit().path}
                  </div>
                </div>
                <Show when={props.onOpen && edit().kind !== "create_directory"}>
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    onClick={() => props.onOpen?.(edit())}
                  >
                    Open diff
                  </Button>
                </Show>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  disabled={props.busy}
                  onClick={() => props.onDecision([edit()], false)}
                >
                  Reject
                </Button>
                <Button
                  type="button"
                  size="xs"
                  disabled={props.busy}
                  onClick={() => props.onDecision([edit()], true)}
                >
                  Accept
                </Button>
              </div>
              <Show
                when={edit().kind !== "create_directory"}
                fallback={
                  <p class="px-2 pb-2 text-[10px] text-muted-foreground">
                    {edit().description ?? "Create directory"}
                  </p>
                }
              >
                <ReviewDiffDetails edit={edit()} />
              </Show>
            </li>
          )}
        </For>
      </ul>
    </section>
  );
}

function ReviewDiffDetails(props: { edit: QueuedEdit_Serialize }) {
  const [open, setOpen] = createSignal(false);
  const diff = createMemo(() => {
    if (!open()) return;
    const original = props.edit.isNewFile ? "" : props.edit.originalContent;
    const proposed = props.edit.proposedContent;
    const lines = diffLines(original, proposed, {
      timeout: 25,
      maxEditLength: 2500,
    });
    if (
      !lines ||
      lines.reduce((total, change) => total + (change.count ?? 0), 0) > 5000
    ) {
      return { original, proposed };
    }
    const left: DiffLine[] = [];
    const right: DiffLine[] = [];
    let removed: string[] = [];
    let added: string[] = [];
    let oldLine = 0;
    let newLine = 0;
    const flushChanges = () => {
      for (
        let index = 0;
        index < Math.max(removed.length, added.length);
        index++
      ) {
        left.push(
          index < removed.length
            ? { text: removed[index], number: ++oldLine, sign: "−" }
            : {},
        );
        right.push(
          index < added.length
            ? { text: added[index], number: ++newLine, sign: "+" }
            : {},
        );
      }
      removed = [];
      added = [];
    };
    for (const change of lines) {
      const text = change.value.replace(/\r?\n$/, "").split(/\r?\n/);
      if (change.added) added.push(...text);
      else if (change.removed) removed.push(...text);
      else {
        flushChanges();
        for (const item of text) {
          left.push({ text: item, number: ++oldLine });
          right.push({ text: item, number: ++newLine });
        }
      }
    }
    flushChanges();
    return { original, proposed, left, right };
  });
  return (
    <div class="border-t border-border/40">
      <button
        type="button"
        aria-expanded={open() ? "true" : "false"}
        class="flex w-full items-center gap-1.5 px-2 py-1 text-left text-[11px] text-muted-foreground"
        onClick={() => setOpen((open) => !open)}
      >
        <Icon
          icon={ArrowDown01Icon}
          size={11}
          class={open() ? "rotate-180" : undefined}
        />
        Show diff
      </button>
      <Show when={diff()}>
        {(data) => (
          <div class="grid max-h-72 grid-cols-2 divide-x divide-border overflow-auto border-t border-border/40">
            <DiffSide text={data().original} lines={data().left} />
            <DiffSide proposed text={data().proposed} lines={data().right} />
          </div>
        )}
      </Show>
    </div>
  );
}

interface DiffLine {
  text?: string;
  number?: number;
  sign?: "+" | "−";
}

function DiffSide(props: {
  text: string;
  lines?: DiffLine[];
  proposed?: boolean;
}) {
  return (
    <div class="min-w-0 font-mono text-[10.5px]">
      <div class="sticky top-0 bg-card px-2 py-1 font-sans text-muted-foreground">
        {props.proposed ? "Proposed" : "Original"}
      </div>
      <Show
        when={props.lines}
        fallback={<pre class="overflow-x-auto p-1">{props.text}</pre>}
      >
        {(lines) => (
          <div class="overflow-x-auto">
            <For each={lines()}>
              {(line) => (
                <div
                  class={cn(
                    "flex min-h-4 gap-1.5 px-1",
                    line.sign === "+" && "bg-emerald-500/10",
                    line.sign === "−" && "bg-destructive/10",
                  )}
                >
                  <span
                    aria-hidden="true"
                    class="w-6 shrink-0 text-right tabular-nums text-muted-foreground"
                  >
                    {line.number}
                  </span>
                  <span class="whitespace-pre">
                    {line.sign ?? " "}
                    {line.text}
                  </span>
                </div>
              )}
            </For>
          </div>
        )}
      </Show>
    </div>
  );
}
