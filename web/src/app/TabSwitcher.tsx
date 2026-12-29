import type { SpaceView_Serialize, Tab_Serialize } from "@/core/commands";
import { nameText, type TabAgents, TabIcon, tabNames } from "@/features/tabs";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
} from "solid-js";

export function createTabSwitcher(
  view: () => SpaceView_Serialize | undefined,
  focus: (id: number) => void,
) {
  type Selection = { order: number[]; index: number };
  const [state, setState] = createSignal<Selection | null>(null);
  const cancel = () => setState(null);
  function step(delta: 1 | -1) {
    setState((prev) => {
      const space = view();
      if (!space || space.activeTabId === null) return null;
      const candidates = new Set(space.tabs.map((tab) => tab.id));
      const order =
        prev?.order ??
        [
          ...new Set([space.activeTabId, ...space.tabMru, ...candidates]),
        ].filter((id) => candidates.has(id));
      return order.length < 2
        ? null
        : {
            order,
            index: ((prev?.index ?? 0) + delta + order.length) % order.length,
          };
    });
  }
  onSettled(() => {
    const release = (event: KeyboardEvent) => {
      const s = state();
      if (
        !s ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey ||
        event.shiftKey
      )
        return;
      cancel();
      const id = s.order[s.index];
      if (id !== s.order[0] && view()?.tabs.some((tab) => tab.id === id))
        focus(id);
    };
    const cancelOnEscape = (event: KeyboardEvent) => {
      if (state() && event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        cancel();
      }
    };
    window.addEventListener("keyup", release, true);
    window.addEventListener("keydown", cancelOnEscape, true);
    window.addEventListener("blur", cancel);
    return () => {
      window.removeEventListener("keyup", release, true);
      window.removeEventListener("keydown", cancelOnEscape, true);
      window.removeEventListener("blur", cancel);
    };
  });
  return { state, step, cancel };
}

function subtitle(tab: Tab_Serialize) {
  if (tab.kind === "terminal")
    return tab.cwd?.split(/[\\/]/).filter(Boolean).slice(-2).join("/");
  if (tab.kind === "editor" || tab.kind === "markdown")
    return tab.path.split(/[\\/]/).filter(Boolean).at(-2);
}

export function TabSwitcherHud(props: {
  view?: SpaceView_Serialize;
  agents?: TabAgents;
  controller: ReturnType<typeof createTabSwitcher>;
}) {
  const names = createMemo(() =>
    props.controller.state()
      ? tabNames(props.view?.tabs ?? [], props.agents)
      : new Map(),
  );
  let list: HTMLDivElement | undefined;
  createEffect(
    () => {
      const state = props.controller.state();
      return state?.order[state.index];
    },
    (id) => {
      if (id === undefined) return;
      list
        ?.querySelector<HTMLElement>(`[data-tab-switcher-id="${id}"]`)
        ?.scrollIntoView?.({ block: "nearest" });
    },
  );
  return (
    <Show when={props.controller.state()}>
      {(s) => (
        <div
          aria-hidden="true"
          class="pointer-events-none fixed inset-0 z-[100] flex items-center justify-center"
        >
          <div
            ref={(element) => (list = element)}
            class="flex max-h-[60vh] w-96 max-w-[calc(100vw-32px)] flex-col gap-0.5 overflow-y-auto rounded-2xl border border-border bg-popover p-1.5 shadow-2xl ring-1 ring-foreground/5"
          >
            <For each={s().order}>
              {(id) => (
                <Show when={props.view?.tabs.find((tab) => tab.id === id)}>
                  {(tab) => (
                    <div
                      data-tab-switcher-id={id}
                      class={[
                        "flex items-center gap-2 rounded-xl px-2.5 py-1.5 text-xs",
                        s().order[s().index] === id
                          ? "bg-accent text-foreground"
                          : "text-muted-foreground",
                      ]}
                    >
                      <TabIcon tab={tab()} agents={props.agents} />
                      <span class="min-w-0 flex-1 truncate">
                        {nameText(names().get(tab().id))}
                      </span>
                      <Show when={subtitle(tab())}>
                        {(path) => (
                          <span class="max-w-[45%] shrink-0 truncate text-[11px] text-muted-foreground">
                            {path()}
                          </span>
                        )}
                      </Show>
                    </div>
                  )}
                </Show>
              )}
            </For>
          </div>
        </div>
      )}
    </Show>
  );
}
