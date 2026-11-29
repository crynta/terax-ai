import { pathParts } from "@shared/modules/command-palette/lib/quickOpen";
import { createMemo, For, Show } from "solid-js";

export function FilePath(props: { path: string; indices: readonly number[] }) {
  const parts = createMemo(() => pathParts(props.path, props.indices));
  return (
    <>
      <span class="max-w-[65%] shrink-0 truncate">
        <For each={parts().name}>
          {(part) => (
            <span
              class={
                part.hit
                  ? "font-semibold text-foreground"
                  : "text-foreground/85"
              }
            >
              {part.text}
            </span>
          )}
        </For>
      </span>
      <Show when={parts().dir.length}>
        <span class="min-w-0 flex-1 truncate text-[11px] font-normal text-muted-foreground">
          <For each={parts().dir}>
            {(part) => (
              <span
                class={part.hit ? "font-medium text-foreground/90" : undefined}
              >
                {part.text}
              </span>
            )}
          </For>
        </span>
      </Show>
    </>
  );
}
