import { IS_MAC } from "@/core/platform";
import { Icon } from "@/ui/Icon";
import { Search01Icon } from "@hugeicons/core-free-icons";
import {
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { PAGES } from "./catalog";
import { type SearchItem, searchSettings } from "./search";

/**
 * The field in the header. Its results replace the page below while there is
 * something typed.
 */
export function SettingsSearch(props: {
  autofocus: boolean;
  query: string;
  onQuery: (query: string) => void;
  onChoose: (item: SearchItem) => void;
}) {
  let input!: HTMLInputElement;
  const [active, setActive] = createSignal(0);
  const [shortcuts, setShortcuts] = createSignal<readonly SearchItem[]>([]);
  const items = createMemo(() => searchSettings(props.query, shortcuts()));
  const open = () => props.query.trim() !== "";
  const current = () => Math.min(active(), items().length - 1);

  const loadShortcuts = () => {
    if (untrack(shortcuts).length) return;
    void import("@/features/shortcuts").then(({ SHORTCUTS }) =>
      setShortcuts(
        SHORTCUTS.filter(({ id }) => id !== "tab.selectByIndex").map(
          ({ id, label, group }) => ({
            id: `shortcut:${id}`,
            page: "shortcuts" as const,
            label,
            words: `shortcut ${group}`,
          }),
        ),
      ),
    );
  };

  onSettled(() => {
    if (props.autofocus) input.focus();
    const find = (event: KeyboardEvent) => {
      const typing =
        event.target instanceof HTMLElement &&
        event.target.matches("input, textarea, [contenteditable]");
      const slash =
        event.key === "/" && !typing && !event.metaKey && !event.ctrlKey;
      const command =
        event.key.toLowerCase() === "f" &&
        (IS_MAC ? event.metaKey : event.ctrlKey);
      if (!slash && !command) return;
      event.preventDefault();
      input.focus();
      input.select();
    };
    window.addEventListener("keydown", find);
    return () => window.removeEventListener("keydown", find);
  });

  const keydown = (event: KeyboardEvent) => {
    if (event.isComposing) return;
    const count = items().length;
    if (event.key === "Escape" && props.query) {
      event.preventDefault();
      props.onQuery("");
    } else if (event.key === "ArrowDown" && count) {
      event.preventDefault();
      setActive((current() + 1) % count);
    } else if (event.key === "ArrowUp" && count) {
      event.preventDefault();
      setActive((current() + count - 1) % count);
    } else if (event.key === "Enter" && count) {
      event.preventDefault();
      props.onChoose(items()[current()]);
    } else return;
    document
      .getElementById(`settings-result-${current()}`)
      ?.scrollIntoView?.({ block: "nearest" });
  };

  return (
    <>
      <div class="relative w-full max-w-80">
        <Icon
          icon={Search01Icon}
          size={13}
          strokeWidth={1.75}
          class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted-foreground"
        />
        <input
          ref={input}
          type="text"
          role="combobox"
          aria-label="Search settings"
          aria-expanded={open() ? "true" : "false"}
          aria-controls="settings-results"
          aria-autocomplete="list"
          aria-activedescendant={
            open() && items().length
              ? `settings-result-${current()}`
              : undefined
          }
          autocomplete="off"
          spellcheck={false}
          placeholder="Search settings"
          value={props.query}
          onFocus={loadShortcuts}
          onInput={(event) => {
            setActive(0);
            props.onQuery(event.currentTarget.value);
          }}
          onKeyDown={keydown}
          class="h-8 w-full rounded-3xl border border-transparent bg-input/50 pr-3 pl-8 text-[12.5px] outline-none transition-[color,box-shadow] placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30"
        />
      </div>
      <Show when={open()}>
        <div class="absolute inset-x-0 top-11 bottom-0 z-10 overflow-y-auto bg-background px-8 pt-6 pb-7 max-sm:px-4">
          <div class="mx-auto w-full max-w-160">
            <Show
              when={items().length}
              fallback={
                <p role="status" class="text-[12.5px] text-muted-foreground">
                  Nothing found for "{props.query.trim()}". Try another word,
                  such as font, alerts or key.
                </p>
              }
            >
              <div
                id="settings-results"
                role="listbox"
                aria-label="Found settings"
                class="divide-y divide-border/50 overflow-hidden rounded-lg border border-border/60 bg-card/60"
              >
                <For each={items()}>
                  {(item, index) => (
                    // biome-ignore lint/a11y/useFocusableInteractive: focus stays in the search field
                    // biome-ignore lint/a11y/useKeyWithClickEvents: the search field handles Enter
                    <div
                      id={`settings-result-${index()}`}
                      role="option"
                      aria-selected={index() === current() ? "true" : "false"}
                      onMouseMove={() => setActive(index())}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => props.onChoose(item)}
                      class="flex min-h-11 items-center justify-between gap-5 px-3.5 py-2 aria-selected:bg-accent/60"
                    >
                      <span class="min-w-0">
                        <span class="block text-[13px] font-medium">
                          {item.label}
                        </span>
                        <Show when={item.text}>
                          <span class="block truncate text-[11.5px] text-muted-foreground">
                            {item.text}
                          </span>
                        </Show>
                      </span>
                      <span class="shrink-0 text-[11.5px] text-muted-foreground">
                        {item.id === item.page
                          ? "Page"
                          : PAGES[item.page].label}
                      </span>
                    </div>
                  )}
                </For>
              </div>
            </Show>
          </div>
        </div>
      </Show>
    </>
  );
}
