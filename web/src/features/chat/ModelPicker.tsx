import { cn } from "@/core/utils";
import { Button } from "@/ui/button";
import { Popover } from "@/ui/Popover";
import { Icon } from "@/ui/Icon";
import {
  ArrowDown01Icon,
  FavouriteIcon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, Show } from "solid-js";
import { type ProviderId, providerNeedsKey } from "./config";

export interface ModelChoice {
  id: string;
  name: string;
  provider?: string;
  providerId?: ProviderId;
  legacy?: boolean;
  description?: string;
  keywords?: string;
}

const tabs = ["All", "Favorites", "Recent"] as const;

export function ModelPicker(props: {
  models: ModelChoice[];
  selected: string;
  favorites: readonly string[];
  recent: readonly string[];
  onSelect: (id: string) => void;
  onFavorite: (id: string) => void;
  onSettings: () => void;
  providerAvailable?: (provider: ProviderId) => boolean;
}) {
  const [query, setQuery] = createSignal("");
  const [tab, setTab] = createSignal<(typeof tabs)[number]>("All");
  const [provider, setProvider] = createSignal("");
  const [index, setIndex] = createSignal(0);
  const catalogue = createMemo(
    () => new Map(props.models.map((model) => [model.id, model])),
  );
  const missingKey = (model: ModelChoice | undefined) => {
    const id = model?.providerId;
    return (
      id !== undefined &&
      providerNeedsKey(id) &&
      props.providerAvailable?.(id) === false
    );
  };
  const providers = createMemo(() => [
    ...new Set(props.models.flatMap((model) => model.provider ?? [])),
  ]);
  const matches = createMemo(() => {
    const source =
      tab() === "Recent"
        ? props.recent.flatMap((id) => {
            const model = catalogue().get(id);
            return model ? [model] : [];
          })
        : props.models;
    const terms = query()
      .toLocaleLowerCase()
      .trim()
      .split(/\s+/)
      .filter(Boolean);
    return source.filter(
      (model) =>
        !model.legacy &&
        (!provider() || model.provider === provider()) &&
        (tab() !== "Favorites" || props.favorites.includes(model.id)) &&
        terms.every((term) =>
          `${model.name} ${model.id} ${model.provider ?? ""} ${model.description ?? ""} ${model.keywords ?? ""}`
            .toLocaleLowerCase()
            .includes(term),
        ),
    );
  });

  return (
    <Popover
      label="Choose model"
      side="top"
      align="end"
      class="w-[28rem] gap-0 overflow-hidden rounded-xl border border-border/70 p-0 shadow-xl"
      onOpen={() => {
        setQuery("");
        setIndex(0);
      }}
      initialFocus='[aria-label="Search models"]'
      trigger={({ id, open, toggle }) => (
        <Button
          type="button"
          size="xs"
          variant="ghost"
          class={cn(
            "ml-auto min-w-0 max-w-36 gap-1 px-1 text-[11px]",
            missingKey(catalogue().get(props.selected))
              ? "text-amber-700 dark:text-amber-400"
              : "text-muted-foreground",
          )}
          title={
            missingKey(catalogue().get(props.selected))
              ? "No API key"
              : undefined
          }
          aria-label="Model"
          aria-haspopup="dialog"
          aria-controls={id}
          aria-expanded={open() ? "true" : "false"}
          onClick={toggle}
        >
          <span class="truncate">
            {catalogue().get(props.selected)?.name ??
              (props.selected || "Default model")}
          </span>
          <Show when={missingKey(catalogue().get(props.selected))}>
            <span class="shrink-0">No key</span>
          </Show>
          <Icon icon={ArrowDown01Icon} size={11} strokeWidth={2} />
        </Button>
      )}
    >
      {(close) => {
        let list!: HTMLDivElement;
        const choose = (id: string) => {
          close();
          if (missingKey(catalogue().get(id))) props.onSettings();
          else props.onSelect(id);
        };
        return (
          <>
            <div class="flex items-center gap-2 border-b border-border/70 px-3 py-2.5">
              <Icon
                icon={Search01Icon}
                size={16}
                strokeWidth={1.75}
                class="text-muted-foreground"
              />
              <input
                type="search"
                aria-label="Search models"
                class="w-full bg-transparent text-xs outline-none"
                placeholder="Search models, providers, capabilities…"
                value={query()}
                onInput={(event) => {
                  setQuery(event.currentTarget.value);
                  setIndex(0);
                }}
                onKeyDown={(event) => {
                  if (event.isComposing || !matches().length) return;
                  if (event.key === "Enter") {
                    event.preventDefault();
                    const model =
                      matches()[Math.min(index(), matches().length - 1)];
                    if (model) choose(model.id);
                  } else if (
                    event.key === "ArrowDown" ||
                    event.key === "ArrowUp"
                  ) {
                    event.preventDefault();
                    const offset = event.key === "ArrowDown" ? 1 : -1;
                    const next =
                      (Math.min(index(), matches().length - 1) +
                        offset +
                        matches().length) %
                      matches().length;
                    setIndex(next);
                    list
                      .querySelectorAll("[data-model-row]")
                      [next]?.scrollIntoView?.({ block: "nearest" });
                  }
                }}
              />
            </div>
            <div class="flex items-center gap-1 border-b border-border/70 px-2 py-1.5">
              <For each={tabs}>
                {(item) => (
                  <Button
                    type="button"
                    size="xs"
                    variant={tab() === item ? "secondary" : "ghost"}
                    aria-pressed={tab() === item ? "true" : "false"}
                    onClick={() => {
                      setTab(item);
                      setIndex(0);
                    }}
                  >
                    {item}
                  </Button>
                )}
              </For>
              <Button
                type="button"
                size="xs"
                variant="ghost"
                class="ml-auto"
                onClick={() => {
                  close();
                  props.onSettings();
                }}
              >
                Configure models
              </Button>
            </div>
            <div class="flex max-h-80 min-h-0">
              <Show when={providers().length}>
                <div class="flex w-28 shrink-0 flex-col gap-0.5 overflow-auto border-r border-border/70 bg-muted/20 p-1.5">
                  <For each={["", ...providers()]}>
                    {(name) => (
                      <Button
                        type="button"
                        size="xs"
                        variant={provider() === name ? "secondary" : "ghost"}
                        class="min-w-0 justify-start rounded-md px-1.5"
                        aria-pressed={provider() === name ? "true" : "false"}
                        onClick={() => {
                          setProvider(name);
                          setIndex(0);
                        }}
                      >
                        <span class="truncate">{name || "All providers"}</span>
                      </Button>
                    )}
                  </For>
                </div>
              </Show>
              <div ref={list} class="min-w-0 flex-1 overflow-auto py-1">
                <Show
                  when={matches().length}
                  fallback={
                    <p class="p-5 text-center text-xs text-muted-foreground">
                      {tab() === "Favorites" && !props.favorites.length
                        ? "No favorites yet."
                        : tab() === "Recent" && !props.recent.length
                          ? "No recently-used models."
                          : "No models match."}
                    </p>
                  }
                >
                  <Show when={provider() && matches().every(missingKey)}>
                    <Button
                      type="button"
                      size="xs"
                      variant="ghost"
                      class="mx-1 text-amber-700 dark:text-amber-400"
                      onClick={() => {
                        close();
                        props.onSettings();
                      }}
                    >
                      Configure {provider()}
                    </Button>
                  </Show>
                  <For each={matches()} keyed={(model) => model.id}>
                    {(model, row) => (
                      <div
                        data-model-row=""
                        class={cn(
                          "mx-1 flex items-center rounded-md",
                          row() === Math.min(index(), matches().length - 1) &&
                            "bg-accent/60",
                        )}
                        onPointerEnter={() => setIndex(row())}
                      >
                        <button
                          type="button"
                          class="min-w-0 flex-1 rounded-md px-2 py-1.5 text-left text-xs focus-visible:ring-1 focus-visible:ring-ring"
                          aria-label={
                            missingKey(model())
                              ? `Configure ${model().provider ?? model().name} for ${model().name}`
                              : model().name
                          }
                          aria-current={
                            model().id === props.selected ? "true" : undefined
                          }
                          onClick={() => choose(model().id)}
                        >
                          <span class="block truncate font-medium">
                            {model().name}
                          </span>
                          <Show when={missingKey(model())}>
                            <span class="block text-[10px] text-amber-700 dark:text-amber-400">
                              No API key
                            </span>
                          </Show>
                          <Show when={model().description || model().provider}>
                            <span class="block truncate text-[10px] text-muted-foreground">
                              {model().description || model().provider}
                            </span>
                          </Show>
                        </button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon-xs"
                          class="mr-1 text-muted-foreground"
                          aria-label={`Favorite ${model().name}`}
                          aria-pressed={
                            props.favorites.includes(model().id)
                              ? "true"
                              : "false"
                          }
                          onClick={() => props.onFavorite(model().id)}
                        >
                          <Icon
                            icon={FavouriteIcon}
                            size={13}
                            strokeWidth={1.75}
                            class={
                              props.favorites.includes(model().id)
                                ? "fill-current"
                                : undefined
                            }
                          />
                        </Button>
                      </div>
                    )}
                  </For>
                </Show>
              </div>
            </div>
          </>
        );
      }}
    </Popover>
  );
}
