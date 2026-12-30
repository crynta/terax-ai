import type { PaneSearchTarget, SearchTarget } from "@/core/searchTarget";
import { toast } from "@/ui/toast";
import {
  type Accessor,
  createEffect,
  createSignal,
  lazy,
  Loading,
  onCleanup,
  Show,
} from "solid-js";

const FindBar = lazy(() => import("./FindBar"), { export: "FindBar" });

export function createPaneFind(target: Accessor<SearchTarget | undefined>) {
  const [opened, setOpened] = createSignal<PaneSearchTarget>();
  let refocus: (() => void) | undefined;

  function open() {
    const active = target();
    if (!active) {
      toast("Find is unavailable in this view", { id: "find-unavailable" });
      return;
    }
    if (active.kind === "editor") return active.open();
    if (active === opened()) refocus?.();
    else setOpened(active);
  }

  function Panel() {
    return (
      <Show when={opened()} keyed>
        {(source) => {
          const [query, setQuery] = createSignal("");
          createEffect(target, (active) => {
            if (active !== source) setOpened(undefined);
          });
          let submitted = "";
          function submit(value: string) {
            if (value === submitted) return;
            submitted = value;
            setQuery(value);
            source.setQuery(value);
          }
          onCleanup(() => {
            refocus = undefined;
            if (submitted) source.setQuery("");
          });
          return (
            <div class="pointer-events-none absolute inset-x-2 top-2 z-20 flex max-h-[calc(100%-1rem)] justify-end [&>*]:pointer-events-auto">
              <Loading>
                <FindBar
                  label={
                    source.kind === "terminal"
                      ? "Find in terminal"
                      : "Filter commits"
                  }
                  registerFocus={(focus) => {
                    refocus = focus;
                  }}
                  query={query()}
                  matches={source.matches?.()}
                  onQuery={submit}
                  onNavigate={source.navigate}
                  onClose={() => {
                    setOpened(undefined);
                    source.focus();
                  }}
                />
              </Loading>
            </div>
          );
        }}
      </Show>
    );
  }
  return { open, Panel };
}
