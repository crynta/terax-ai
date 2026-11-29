import type { Value } from "@/core/commands";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { CheckmarkSquare02Icon, SquareIcon } from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import { createMemo, For, Show } from "solid-js";
import { record, string } from "./turnView";

export function TodoStrip(props: { items: Value[] }) {
  const todos = createMemo(() =>
    props.items.flatMap((raw) => {
      const todo = record(raw);
      const id = string(todo?.id);
      const title = string(todo?.title);
      const status = string(todo?.status);
      return id && title && status
        ? [{ id, title, status, description: string(todo?.description) }]
        : [];
    }),
  );
  const completed = createMemo(
    () => todos().filter((todo) => todo.status === "completed").length,
  );
  return (
    <Show when={todos().length}>
      <div class="flex max-h-[35%] min-h-0 shrink-0 flex-col border-t-2 border-border/40 bg-muted/80 px-3 py-1.5 shadow-[0_-4px_12px_-8px_rgba(0,0,0,0.2)]">
        <div class="my-1.5 flex shrink-0 items-center gap-2 text-[11px]">
          <span class="font-medium">Todos</span>
          <progress
            aria-label="Todos completed"
            class="h-1 min-w-0 flex-1 accent-current"
            value={completed()}
            max={todos().length}
          />
          <span class="font-mono text-muted-foreground tabular-nums">
            {completed()}/{todos().length}
          </span>
        </div>
        <ul class="flex min-h-0 flex-col gap-0.5 overflow-auto">
          <For each={todos()} keyed={(todo) => todo.id}>
            {(todo) => (
              <li
                title={todo().description}
                class={cn(
                  "flex items-start gap-2 rounded px-1.5 py-1 text-[11px] leading-snug",
                  todo().status === "in_progress" &&
                    "border-l-2 border-foreground/50 bg-muted/40",
                )}
              >
                <span
                  class="mt-0.5 flex size-3.5 shrink-0 items-center"
                  aria-hidden="true"
                >
                  <Show
                    when={todo().status === "in_progress"}
                    fallback={
                      <Icon
                        icon={
                          todo().status === "completed"
                            ? CheckmarkSquare02Icon
                            : SquareIcon
                        }
                        size={14}
                        strokeWidth={1.75}
                      />
                    }
                  >
                    <Spinner class="size-3" />
                  </Show>
                </span>
                <span
                  class={cn(
                    "min-w-0 flex-1",
                    todo().status === "completed"
                      ? "text-muted-foreground/60 line-through"
                      : todo().status === "pending" && "text-muted-foreground",
                  )}
                >
                  {todo().title}
                </span>
              </li>
            )}
          </For>
        </ul>
      </div>
    </Show>
  );
}
