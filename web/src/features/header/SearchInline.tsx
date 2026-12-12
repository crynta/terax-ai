import type { SearchTarget } from "@/core/searchTarget";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Cancel01Icon, Search01Icon } from "@hugeicons/core-free-icons";
import { createEffect, createSignal, onSettled, Show } from "solid-js";

export function SearchInline(props: {
  target?: SearchTarget | null;
  compact: boolean;
  shortcut?: string;
  registerFocus?: (focus: (() => void) | undefined) => void;
}) {
  const [query, renderQuery] = createSignal("");
  // compositionend and the final input can arrive before Solid flushes.
  // Submitting the same query twice would skip the first result.
  let submitted = "";
  const setQuery = (value: string) => {
    submitted = value;
    renderQuery(value);
  };
  const [open, setOpen] = createSignal(false);
  const expanded = () => !props.compact || open();
  const matches = () => {
    const result = props.target?.matches?.();
    return query() && result?.query === query() ? result : undefined;
  };
  const wideCount = () => (matches()?.total ?? 0) >= 10_000;
  const label = () => {
    const base = props.target?.kind === "git-history" ? "Git search" : "Search";
    return props.shortcut ? `${base} (${props.shortcut})` : base;
  };
  let input: HTMLInputElement | undefined;
  let pendingFocus = false;

  const focus = () => {
    if (expanded()) input?.focus();
    else {
      pendingFocus = true;
      setOpen(true);
    }
  };

  onSettled(() => {
    const register = props.registerFocus;
    register?.(focus);
    return () => {
      register?.(undefined);
      input = undefined;
    };
  });
  createEffect(
    () => props.target,
    (target) => {
      setQuery("");
      if (input && document.activeElement !== input) setOpen(false);
      return () => target?.clearQuery();
    },
  );

  const search = (value: string) => {
    if (value === submitted) return;
    setQuery(value);
    props.target?.setQuery(value);
  };
  const clear = () => {
    setQuery("");
    props.target?.clearQuery();
  };

  return (
    <div
      class="relative h-7 shrink-0 transition-[width] duration-200 ease-out"
      style={{ width: expanded() ? "192px" : "28px" }}
    >
      <Show
        when={expanded()}
        fallback={
          <div class="absolute inset-0 flex items-center justify-end animate-in fade-in-0 duration-150">
            <Button
              variant="ghost"
              size="icon"
              class="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
              onClick={focus}
              title={label()}
              aria-label={label()}
            >
              <Icon icon={Search01Icon} size={15} strokeWidth={1.75} />
            </Button>
          </div>
        }
      >
        <div
          class="absolute inset-0 flex cursor-text items-center gap-1 rounded-3xl border border-transparent bg-muted/80 px-2 focus-within:border-ring animate-in fade-in-0 duration-150"
          onPointerDown={(event) => {
            if (event.button !== 0 || event.target !== event.currentTarget)
              return;
            event.preventDefault();
            input?.focus();
          }}
        >
          <Show when={!wideCount()}>
            <Icon
              icon={Search01Icon}
              size={13}
              strokeWidth={1.75}
              class="pointer-events-none shrink-0 text-muted-foreground"
            />
          </Show>
          <Input
            ref={(element) => {
              input = element;
              if (!pendingFocus) return;
              pendingFocus = false;
              queueMicrotask(() => {
                if (element.isConnected) element.focus();
              });
            }}
            value={query()}
            placeholder={label()}
            aria-label={label()}
            class="h-full flex-1 border-0 bg-transparent px-0 text-[13px]! placeholder:text-muted-foreground/70 focus-visible:ring-0"
            onInput={(event) => {
              if (!event.isComposing) search(event.currentTarget.value);
            }}
            onCompositionEnd={(event) => search(event.currentTarget.value)}
            onBlur={() => {
              if (props.compact && !submitted) setOpen(false);
            }}
            onKeyDown={(event) => {
              if (event.isComposing || event.keyCode === 229) return;
              if (event.key === "Enter") {
                event.preventDefault();
                if (!event.currentTarget.value) return;
                const target = props.target;
                if (event.shiftKey)
                  target?.findPrevious?.(event.currentTarget.value);
                else target?.findNext?.(event.currentTarget.value);
              } else if (event.key === "Escape") {
                event.preventDefault();
                clear();
                if (props.compact) setOpen(false);
                props.target?.focus();
              }
            }}
          />
          <Show when={matches()}>
            {(result) => (
              <output
                aria-label="Search matches"
                class={[
                  "pointer-events-none shrink-0 whitespace-nowrap tabular-nums select-none",
                  wideCount() ? "text-[10px]" : "text-[11px]",
                  result().total ? "text-muted-foreground" : "text-destructive",
                ]}
              >
                {result().current ? `${result().current}/` : ""}
                {result().total}
                {result().truncated ? "+" : ""}
              </output>
            )}
          </Show>
          <Show when={query()}>
            <button
              type="button"
              onClick={() => {
                clear();
                input?.focus();
              }}
              class="shrink-0 cursor-pointer rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
              aria-label="Clear search"
            >
              <Icon icon={Cancel01Icon} size={11} strokeWidth={2} />
            </button>
          </Show>
        </div>
      </Show>
    </div>
  );
}
