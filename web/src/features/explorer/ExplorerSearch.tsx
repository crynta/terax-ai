import { commands, type SearchHit, type WorkspaceEnv } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { FileIcon, FolderIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { ScrollArea } from "@/ui/scroll-area";
import { Cancel01Icon, Search01Icon } from "@hugeicons/core-free-icons";
import { createEffect, createSignal, For, onSettled, Show } from "solid-js";

export function ExplorerSearch(props: {
  root: string;
  workspace?: WorkspaceEnv | null;
  enabled: boolean;
  showHidden: boolean;
  query: string;
  setQuery(query: string): void;
  onClose(): void;
  onOpenFile(path: string): void;
  onReveal(path: string): void;
  onMenu(event: MouseEvent | KeyboardEvent, hit: SearchHit): void;
}) {
  let input!: HTMLInputElement;
  let resultsElement: HTMLDivElement | undefined;
  let lastKeyboard = 0;
  const [hits, setHits] = createSignal<SearchHit[]>([]);
  const [selected, setSelected] = createSignal(0);
  const [searching, setSearching] = createSignal(false);
  const [truncated, setTruncated] = createSignal(false);
  const [error, setError] = createSignal("");

  onSettled(() => input.focus({ preventScroll: true }));
  createEffect(
    () => [props.query.trim(), props.showHidden, props.enabled] as const,
    ([query, showHidden, enabled]) => {
      setError("");
      const search = enabled && query.length >= 2;
      setSearching(search);
      if (!search) {
        setHits([]);
        setSelected(0);
        setTruncated(false);
        return;
      }
      let live = true;
      const timer = setTimeout(() => {
        void commands
          .fsSearch(
            props.root,
            query,
            200,
            props.workspace ?? null,
            showHidden,
            "explorer-search",
            false,
            false,
          )
          .then(
            (result) => {
              if (!live) return;
              setSearching(false);
              setHits(result.cancelled ? [] : result.hits);
              setSelected(0);
              setTruncated(!result.cancelled && result.truncated);
            },
            (failure) => {
              if (!live) return;
              setSearching(false);
              setHits([]);
              setTruncated(false);
              setError(errorText(failure));
            },
          );
      }, 300);
      return () => {
        live = false;
        clearTimeout(timer);
      };
    },
  );
  createEffect(
    () => [selected(), hits()] as const,
    ([index]) => {
      resultsElement
        ?.querySelector(`[data-index="${index}"]`)
        ?.scrollIntoView?.({ block: "nearest" });
    },
  );

  function open(hit: SearchHit | undefined) {
    if (!hit) return;
    if (hit.is_dir) props.onReveal(hit.path);
    else props.onOpenFile(hit.path);
  }

  return (
    <div class={["flex flex-col", props.query.trim() && "min-h-0 flex-1"]}>
      <div class="relative shrink-0 animate-in fade-in-0 slide-in-from-top-3 px-2 py-1.5 duration-200 ease-out">
        <Icon
          icon={Search01Icon}
          size={13}
          strokeWidth={2}
          class="absolute top-1/2 left-4 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          ref={(element: HTMLInputElement) => {
            input = element;
          }}
          value={props.query}
          onInput={(event) => props.setQuery(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.isComposing || event.keyCode === 229) return;
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              props.onClose();
              return;
            }
            const list = hits();
            if (!list.length) return;
            if (event.key === "Enter") {
              event.preventDefault();
              open(list[selected()]);
            } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              lastKeyboard = Date.now();
              const delta = event.key === "ArrowDown" ? 1 : -1;
              setSelected(
                (index) => (index + delta + list.length) % list.length,
              );
            }
          }}
          placeholder="Search files…"
          aria-label="Search files"
          class="h-7 pr-7 pl-6.5 text-xs"
        />
        <Show when={props.query}>
          <button
            type="button"
            onClick={() => {
              props.setQuery("");
              input.focus();
            }}
            class="absolute top-1/2 right-3.5 -translate-y-1/2 rounded p-0.5 text-muted-foreground outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50"
            aria-label="Clear search"
          >
            <Icon icon={Cancel01Icon} size={11} strokeWidth={2} />
          </button>
        </Show>
      </div>
      <Show when={props.query.trim()}>
        <ScrollArea class="min-h-0 flex-1">
          <div class="py-1" ref={resultsElement}>
            <Show
              when={hits().length}
              fallback={
                <div
                  class={[
                    "px-3 py-1 text-xs",
                    error() ? "text-destructive" : "text-muted-foreground",
                  ]}
                >
                  {error() || (searching() ? "Searching…" : "No matches")}
                </div>
              }
            >
              <For each={hits()} keyed={(hit) => hit.path}>
                {(hit, index) => (
                  <button
                    type="button"
                    data-index={index()}
                    onClick={() => open(hit())}
                    onContextMenu={(event) => props.onMenu(event, hit())}
                    onKeyDown={(event) => {
                      if (
                        event.key === "ContextMenu" ||
                        (event.key === "F10" && event.shiftKey)
                      )
                        props.onMenu(event, hit());
                    }}
                    onMouseEnter={() => {
                      if (Date.now() - lastKeyboard > 250) setSelected(index());
                    }}
                    class={[
                      "flex h-6 w-full items-center gap-2 rounded-sm px-2 text-left text-[13px] outline-none focus-visible:bg-accent",
                      index() === selected()
                        ? "bg-accent text-foreground"
                        : "text-foreground/85",
                    ]}
                    title={hit().path}
                  >
                    <Show
                      when={hit().is_dir}
                      fallback={
                        <FileIcon name={hit().name} class="size-4 shrink-0" />
                      }
                    >
                      <FolderIcon name={hit().name} class="size-4 shrink-0" />
                    </Show>
                    <span class="truncate">{hit().name}</span>
                    <span class="min-w-0 flex-1 truncate text-right text-[11px] text-muted-foreground">
                      {hit().rel.slice(0, -hit().name.length - 1)}
                    </span>
                  </button>
                )}
              </For>
            </Show>
            <Show when={truncated() && hits().length}>
              <div class="px-3 py-1.5 text-xs text-muted-foreground">
                Only the first {hits().length} are shown. Type more to narrow it
                down.
              </div>
            </Show>
          </div>
        </ScrollArea>
      </Show>
    </div>
  );
}
