import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Cancel01Icon, Search01Icon } from "@hugeicons/core-free-icons";
import { createEffect, createSignal, onSettled, Show } from "solid-js";

export type SearchTarget = {
  kind: "terminal" | "editor" | "git-history";
  setQuery: (query: string) => void;
  clearQuery: () => void;
  findNext?: (query: string) => void;
  findPrevious?: (query: string) => void;
  focus: () => void;
};

export function SearchInline(props: {
  target?: SearchTarget | null;
  compact: boolean;
  shortcut?: string;
  registerFocus?: (focus: () => void) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [open, setOpen] = createSignal(false);
  const expanded = () => !props.compact || open();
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
    props.registerFocus?.(focus);
    return () => {
      input = undefined;
    };
  });
  createEffect(
    () => props.target,
    (target) => {
      return () => target?.clearQuery();
    },
  );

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
        <div class="absolute inset-0 animate-in fade-in-0 duration-150">
          <Icon
            icon={Search01Icon}
            size={13}
            strokeWidth={1.75}
            class="pointer-events-none absolute top-1/2 left-2 -translate-y-1/2 text-muted-foreground"
          />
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
            class="h-7 w-full bg-muted/80 pr-7 pl-7 text-[13px]! placeholder:text-muted-foreground/70 focus-visible:ring-0"
            onInput={(event) => {
              const next = event.currentTarget.value;
              setQuery(next);
              props.target?.setQuery(next);
            }}
            onBlur={() => {
              if (props.compact && !query()) setOpen(false);
            }}
            onKeyDown={(event) => {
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
          <Show when={query()}>
            <button
              type="button"
              onClick={() => {
                clear();
                input?.focus();
              }}
              class="absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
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
