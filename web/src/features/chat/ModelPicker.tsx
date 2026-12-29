import { cn } from "@/core/utils";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Popover } from "@/ui/Popover";
import {
  ArrowDown01Icon,
  Clock01Icon,
  FavouriteIcon,
  Key01Icon,
  LayoutGridIcon,
  Search01Icon,
  Settings01Icon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import {
  createMemo,
  createSignal,
  type Element,
  For,
  flush,
  onSettled,
  Show,
} from "solid-js";
import { type ProviderId, providerNeedsKey } from "./config";
import { ProviderIcon } from "./ProviderIcon";

export interface ModelChoice {
  id: string;
  name: string;
  provider?: string;
  providerId?: ProviderId;
  legacy?: boolean;
  description?: string;
  keywords?: string;
}

const lists = [
  { name: "All", icon: LayoutGridIcon },
  { name: "Favorites", icon: FavouriteIcon },
  { name: "Recent", icon: Clock01Icon },
] as const;

type Provider = { name: string; id?: ProviderId; locked: boolean };

/** One place on the left: a list of its own, or the models of a provider. */
function Place(props: {
  name: string;
  hint?: string;
  active: boolean;
  dim?: boolean;
  choose(): void;
  children: Element;
}) {
  return (
    <button
      type="button"
      aria-label={props.name}
      aria-pressed={props.active ? "true" : "false"}
      title={props.hint ?? props.name}
      onClick={() => props.choose()}
      class={[
        "flex size-8 shrink-0 items-center justify-center rounded-lg outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring/50",
        props.active
          ? "bg-accent text-foreground"
          : "hover:bg-accent/50 hover:text-foreground",
        !props.active &&
          (props.dim ? "text-muted-foreground/45" : "text-muted-foreground"),
      ]}
    >
      {props.children}
    </button>
  );
}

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
  const [place, setPlace] = createSignal("All");
  const [index, setIndex] = createSignal(0);
  const catalogue = createMemo(
    () => new Map(props.models.map((model) => [model.id, model])),
  );
  const locked = (id?: ProviderId) =>
    id !== undefined &&
    providerNeedsKey(id) &&
    props.providerAvailable?.(id) === false;
  const missingKey = (model?: ModelChoice) => locked(model?.providerId);
  const current = () => catalogue().get(props.selected);
  /** What is in use, then what has a key, then what runs here, then the rest. */
  const rank = (id?: ProviderId) => {
    if (locked(id)) return 3;
    if (id && id === current()?.providerId) return 0;
    return id && providerNeedsKey(id) ? 1 : 2;
  };
  const usableFirst = <T,>(
    items: T[],
    id: (item: T) => ProviderId | undefined,
  ) => [...items].sort((a, b) => rank(id(a)) - rank(id(b)));
  const providers = createMemo(() => {
    const all = new Map<string, Provider>();
    for (const { provider: name, providerId: id } of props.models)
      if (name && !all.has(name))
        all.set(name, { name, id, locked: locked(id) });
    return usableFirst([...all.values()], (provider) => provider.id);
  });
  const provider = () => providers().find(({ name }) => name === place());
  const matches = createMemo(() => {
    const source =
      place() === "Recent"
        ? props.recent.flatMap((id) => catalogue().get(id) ?? [])
        : usableFirst(props.models, (model) => model.providerId);
    const terms = query()
      .toLocaleLowerCase()
      .trim()
      .split(/\s+/)
      .filter(Boolean);
    return source.filter(
      (model) =>
        !model.legacy &&
        (!provider() || model.provider === place()) &&
        (place() !== "Favorites" || props.favorites.includes(model.id)) &&
        terms.every((term) =>
          `${model.name} ${model.id} ${model.provider ?? ""} ${model.description ?? ""} ${model.keywords ?? ""}`
            .toLocaleLowerCase()
            .includes(term),
        ),
    );
  });
  const at = () => Math.min(index(), matches().length - 1);
  const go = (name: string) => {
    setPlace(name);
    setIndex(0);
  };

  return (
    <Popover
      label="Choose model"
      side="top"
      align="end"
      class="w-[25rem] gap-0 overflow-hidden rounded-2xl p-0"
      onOpen={() => {
        setQuery("");
        go("All");
        flush();
        setIndex(
          Math.max(
            0,
            matches().findIndex(({ id }) => id === props.selected),
          ),
        );
      }}
      initialFocus='[aria-label="Search models"]'
      trigger={({ id, open, toggle }) => (
        <Button
          type="button"
          size="xs"
          variant="ghost"
          class="ml-auto min-w-0 max-w-44 gap-1.5 rounded-lg px-1.5 text-[11px] text-muted-foreground"
          title={missingKey(current()) ? "No API key" : undefined}
          aria-label="Model"
          aria-haspopup="dialog"
          aria-controls={id}
          aria-expanded={open() ? "true" : "false"}
          onClick={toggle}
        >
          <Show when={current()?.providerId}>
            {(id) => <ProviderIcon provider={id()} size={13} />}
          </Show>
          <span class="truncate">
            {current()?.name ?? (props.selected || "Default model")}
          </span>
          <Show when={missingKey(current())}>
            <Icon
              icon={Key01Icon}
              size={12}
              strokeWidth={1.75}
              role="img"
              aria-label="No API key"
              class="text-amber-600 dark:text-amber-400"
            />
          </Show>
          <Icon
            icon={ArrowDown01Icon}
            size={11}
            strokeWidth={2}
            class="shrink-0"
          />
        </Button>
      )}
    >
      {(close) => {
        let list!: HTMLDivElement;
        onSettled(() => {
          list
            .querySelector('[aria-current="true"]')
            ?.scrollIntoView?.({ block: "nearest" });
        });
        const settings = () => {
          close();
          props.onSettings();
        };
        const choose = (id: string) => {
          if (missingKey(catalogue().get(id))) return settings();
          close();
          props.onSelect(id);
        };
        return (
          <>
            <div class="flex items-center gap-2 border-b border-border/70 py-1.5 pr-1.5 pl-3.5">
              <Icon
                icon={Search01Icon}
                size={14}
                strokeWidth={1.75}
                class="shrink-0 text-muted-foreground"
              />
              <input
                type="search"
                aria-label="Search models"
                class="h-7 w-full min-w-0 bg-transparent text-[13px] outline-none placeholder:text-muted-foreground"
                placeholder="Search models"
                value={query()}
                onInput={(event) => {
                  setQuery(event.currentTarget.value);
                  setIndex(0);
                }}
                onKeyDown={(event) => {
                  if (event.isComposing || !matches().length) return;
                  if (event.key === "Enter") {
                    event.preventDefault();
                    const model = matches()[at()];
                    if (model) choose(model.id);
                  } else if (
                    event.key === "ArrowDown" ||
                    event.key === "ArrowUp"
                  ) {
                    event.preventDefault();
                    const count = matches().length;
                    const offset = event.key === "ArrowDown" ? 1 : -1;
                    const next = (at() + offset + count) % count;
                    setIndex(next);
                    list
                      .querySelectorAll("[data-model-row]")
                      [next]?.scrollIntoView?.({ block: "nearest" });
                  }
                }}
              />
              <Button
                type="button"
                size="icon-xs"
                variant="ghost"
                class="size-7 rounded-lg text-muted-foreground"
                aria-label="Configure models"
                title="Configure models"
                onClick={settings}
              >
                <Icon icon={Settings01Icon} size={14} strokeWidth={1.75} />
              </Button>
            </div>
            <div class="flex h-80 min-h-0">
              <div class="no-scrollbar flex w-11 shrink-0 flex-col items-center gap-0.5 overflow-y-auto border-r border-border/70 py-1.5">
                <For each={lists}>
                  {({ name, icon }) => (
                    <Place
                      name={name}
                      active={place() === name}
                      choose={() => go(name)}
                    >
                      <Icon icon={icon} size={16} strokeWidth={1.75} />
                    </Place>
                  )}
                </For>
                <Show when={providers().length}>
                  <span
                    aria-hidden="true"
                    class="my-1 h-px w-5 shrink-0 bg-border"
                  />
                </Show>
                <For each={providers()} keyed={(item) => item.name}>
                  {(item) => (
                    <Place
                      name={item().name}
                      hint={
                        item().locked ? `${item().name}, no API key` : undefined
                      }
                      dim={item().locked}
                      active={place() === item().name}
                      choose={() => go(item().name)}
                    >
                      <Show
                        when={item().id}
                        fallback={item().name.slice(0, 1).toUpperCase()}
                      >
                        {(id) => <ProviderIcon provider={id()} size={16} />}
                      </Show>
                    </Place>
                  )}
                </For>
              </div>
              <div
                ref={list}
                class="flex min-w-0 flex-1 flex-col gap-px overflow-y-auto p-1.5"
              >
                <Show when={provider()?.locked}>
                  <button
                    type="button"
                    class="mb-1 flex h-8 shrink-0 items-center gap-2 rounded-lg bg-muted/60 px-2 text-xs font-medium outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50"
                    onClick={settings}
                  >
                    <Icon icon={Key01Icon} size={14} strokeWidth={1.75} />
                    Add {provider()?.name} key
                  </button>
                </Show>
                <For
                  each={matches()}
                  keyed={(model) => model.id}
                  fallback={
                    <p class="m-auto text-xs text-muted-foreground">
                      {query()
                        ? "No model found"
                        : place() === "Favorites"
                          ? "No favorites yet"
                          : "Nothing used yet"}
                    </p>
                  }
                >
                  {(model, row) => {
                    const favorite = () => props.favorites.includes(model().id);
                    const chosen = () => model().id === props.selected;
                    return (
                      <div
                        data-model-row=""
                        class={cn(
                          "group/model flex h-8 shrink-0 items-center rounded-lg pr-1",
                          row() === at() && "bg-accent",
                        )}
                        onPointerMove={() => {
                          if (index() !== row()) setIndex(row());
                        }}
                      >
                        <button
                          type="button"
                          class={[
                            "flex h-full min-w-0 flex-1 items-center gap-2 rounded-lg px-2 text-left text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
                            missingKey(model()) && "opacity-50",
                          ]}
                          title={model().description}
                          aria-label={
                            missingKey(model())
                              ? `Configure ${model().provider ?? model().name} for ${model().name}`
                              : model().name
                          }
                          aria-current={chosen() ? "true" : undefined}
                          onClick={() => choose(model().id)}
                        >
                          <Show when={!provider() && model().providerId}>
                            {(id) => (
                              <ProviderIcon
                                provider={id()}
                                size={14}
                                className="shrink-0 text-muted-foreground"
                              />
                            )}
                          </Show>
                          <span class="max-w-full shrink-0 truncate font-medium">
                            {model().name}
                          </span>
                          <span class="min-w-0 truncate text-[11px] text-muted-foreground">
                            {model().description}
                          </span>
                        </button>
                        <Show when={chosen()}>
                          <Icon
                            icon={Tick02Icon}
                            size={14}
                            strokeWidth={2}
                            class="mx-1 shrink-0"
                          />
                        </Show>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon-xs"
                          class={cn(
                            "rounded-md",
                            favorite()
                              ? "text-foreground"
                              : "text-muted-foreground opacity-0 group-hover/model:opacity-100 focus-visible:opacity-100",
                          )}
                          aria-label={`Favorite ${model().name}`}
                          aria-pressed={favorite() ? "true" : "false"}
                          onClick={() => props.onFavorite(model().id)}
                        >
                          <Icon
                            icon={FavouriteIcon}
                            size={13}
                            strokeWidth={1.75}
                            class={favorite() ? "fill-current" : undefined}
                          />
                        </Button>
                      </div>
                    );
                  }}
                </For>
              </div>
            </div>
          </>
        );
      }}
    </Popover>
  );
}
