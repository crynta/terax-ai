import type {
  CloseTarget,
  SpaceMeta_Serialize,
  SpaceView_Serialize,
  Tab_Serialize,
  TabEdge,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { InlineRename } from "@/features/tabs/InlineRename";
import {
  type TabAgents,
  TabIcon,
  tabLabel,
} from "@/features/tabs/tabPresentation";
import { workspaceAction } from "@/features/tabs/workspaceAction";
import { Icon } from "@/ui/Icon";
import { Kbd } from "@/ui/kbd";
import {
  ArrowDown01Icon,
  ArrowRight01Icon,
  Cancel01Icon,
  Delete02Icon,
  PencilEdit02Icon,
  PlusSignIcon,
} from "@hugeicons/core-free-icons";
import { type JSX, Portal } from "@solidjs/web";
import {
  createEffect,
  createSignal,
  createUniqueId,
  For,
  onSettled,
  Show,
  untrack,
} from "solid-js";

type Props = {
  open: boolean;
  onOpenChange(open: boolean): void;
  spaces: readonly SpaceMeta_Serialize[];
  activeId: string | null;
  activeView?: SpaceView_Serialize;
  root?: string | null;
  agents?: TabAgents;
  shortcut?: string;
  onClose(target: CloseTarget): void;
};

type Source =
  | { kind: "space"; id: string }
  | { kind: "tab"; id: number; spaceId: string };
type Target =
  | { kind: "space"; id: string; edge: TabEdge }
  | { kind: "tab"; id: number; edge: TabEdge }
  | { kind: "into"; id: string };

const colors = [
  "oklch(0.62 0.17 254)",
  "oklch(0.60 0.18 296)",
  "oklch(0.65 0.16 162)",
  "oklch(0.74 0.16 78)",
  "oklch(0.64 0.20 18)",
  "oklch(0.68 0.13 212)",
  "oklch(0.68 0.18 44)",
  "oklch(0.66 0.19 350)",
];

function accent(space: SpaceMeta_Serialize) {
  return colors[space.color ?? -1] ?? "var(--primary)";
}

function SpaceAvatar(props: { space: SpaceMeta_Serialize; active: boolean }) {
  return (
    <span
      aria-hidden="true"
      class={[
        "flex size-5 shrink-0 items-center justify-center rounded-[5px] text-[10px] font-semibold leading-none ring-1 ring-inset",
        props.active
          ? "ring-transparent"
          : "ring-border/50 text-muted-foreground",
      ]}
      style={
        props.active
          ? {
              color: accent(props.space),
              "background-color": `color-mix(in oklch, ${accent(props.space)} 16%, transparent)`,
              "box-shadow": `inset 0 0 0 1px color-mix(in oklch, ${accent(props.space)} 35%, transparent)`,
            }
          : undefined
      }
    >
      {props.space.name.trim()[0]?.toUpperCase() || "?"}
    </span>
  );
}

export function SpaceSwitcher(props: Props) {
  const id = createUniqueId();
  const current = () =>
    props.spaces.find((space) => space.id === props.activeId);
  let trigger!: HTMLButtonElement;
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set());
  createEffect(
    () => (props.open ? props.activeId : null),
    (activeId) => {
      if (activeId)
        setExpanded((previous) =>
          previous.has(activeId) ? previous : new Set(previous).add(activeId),
        );
    },
  );

  return (
    <div class="relative shrink-0">
      <Show when={current()}>
        <button
          ref={trigger}
          type="button"
          aria-haspopup="dialog"
          aria-expanded={props.open ? "true" : "false"}
          aria-controls={props.open ? id : undefined}
          title={props.shortcut ? `Spaces · ${props.shortcut}` : "Spaces"}
          data-state={props.open ? "open" : "closed"}
          class="flex h-7 shrink-0 items-center gap-2 rounded-md px-2 text-muted-foreground/90 outline-none transition-colors hover:bg-accent hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground"
          onClick={() => props.onOpenChange(!props.open)}
        >
          <span class="max-w-36 truncate text-xs font-medium">
            {current()?.name}
          </span>
          <Icon
            icon={ArrowRight01Icon}
            size={14}
            strokeWidth={1.75}
            class="shrink-0 opacity-65"
          />
        </button>
        <Show when={props.open}>
          <SpaceList
            id={id}
            trigger={trigger}
            state={props}
            expanded={expanded}
            toggle={(id) =>
              setExpanded((previous) => {
                const next = new Set(previous);
                if (!next.delete(id)) next.add(id);
                return next;
              })
            }
          />
        </Show>
      </Show>
    </div>
  );
}

function ConnectedSpace(props: {
  id: string;
  view: SpaceView_Serialize | undefined;
  children: (tabs: () => readonly Tab_Serialize[]) => JSX.Element;
}) {
  const topic = useTopic(`space:${untrack(() => props.id)}`);
  const tabs = () =>
    (props.view ?? (topic.value as SpaceView_Serialize | undefined))?.tabs ??
    [];
  return props.children(tabs);
}

function SpaceList(props: {
  id: string;
  trigger: HTMLButtonElement;
  state: Props;
  expanded: () => ReadonlySet<string>;
  toggle(id: string): void;
}) {
  const state = props.state;
  const [editing, setEditing] = createSignal<string>();
  const [dragging, setDragging] = createSignal<Source>();
  const [drop, setDrop] = createSignal<Target>();
  const [overlay, setOverlay] = createSignal<{ x: number; y: number }>();
  let panel!: HTMLDivElement;
  let drag:
    | {
        source: Source;
        pointer: number;
        x: number;
        y: number;
        active: boolean;
        target?: Target;
      }
    | undefined;

  function close(restore = true) {
    state.onOpenChange(false);
    if (restore) props.trigger.focus({ preventScroll: true });
  }
  onSettled(() => {
    const syncPosition = () => {
      const { left, bottom } = props.trigger.getBoundingClientRect();
      panel.style.left = `${Math.max(4, Math.min(left, window.innerWidth - panel.offsetWidth - 4))}px`;
      panel.style.top = `${bottom + 6}px`;
    };
    syncPosition();
    panel.focus({ preventScroll: true });
    const listeners = new AbortController();
    document.addEventListener(
      "pointerdown",
      (event) => {
        if (
          event.target instanceof Node &&
          !panel.contains(event.target) &&
          !props.trigger.contains(event.target)
        )
          close(false);
      },
      { signal: listeners.signal },
    );
    window.addEventListener("resize", syncPosition, {
      signal: listeners.signal,
    });
    return () => listeners.abort();
  });

  function createSpace() {
    const space = state.spaces.find((entry) => entry.id === state.activeId);
    if (!space) return;
    const active = state.activeView?.tabs.find(
      (tab) => tab.id === state.activeView?.activeTabId,
    );
    void workspaceAction({
      kind: "createSpace",
      name: `Space ${state.spaces.length + 1}`,
      root:
        (active?.kind === "terminal" ? active.cwd : null) ??
        state.root ??
        space.root,
      env: space.env,
    });
  }
  function setActive(id: string) {
    void workspaceAction({ kind: "switchSpace", spaceId: id });
    close();
  }
  function jumpTo(tabId: number) {
    void workspaceAction({ kind: "focusTab", tabId });
    close();
  }

  function start(event: PointerEvent, source: Source) {
    if (event.button !== 0 || drag) return;
    drag = {
      source,
      pointer: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      active: false,
    };
    (event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId);
  }
  function findDrop(event: PointerEvent, source: Source): Target | undefined {
    const hovered = document.elementFromPoint(event.clientX, event.clientY);
    const node =
      source.kind === "space"
        ? hovered?.closest<HTMLElement>('[data-drop="space"]')
        : hovered?.closest<HTMLElement>("[data-drop]");
    if (!node || !panel.contains(node)) return;
    const rect = node.getBoundingClientRect();
    const edge =
      event.clientY < rect.top + rect.height / 2 ? "before" : "after";
    const space = node.dataset.spaceId;
    if (source.kind === "space")
      return space && source.id !== space
        ? { kind: "space", id: space, edge }
        : undefined;
    if (space)
      return source.spaceId !== space ? { kind: "into", id: space } : undefined;
    const tab = Number(node.dataset.tabId);
    if (Number.isSafeInteger(tab) && tab !== source.id)
      return { kind: "tab", id: tab, edge };
  }
  function move(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.pointer) return;
    if (
      !drag.active &&
      Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5
    )
      return;
    if (!drag.active) {
      drag.active = true;
      setDragging(drag.source);
    }
    drag.target = findDrop(event, drag.source);
    setDrop(drag.target);
    setOverlay({ x: event.clientX + 12, y: event.clientY + 8 });
  }
  function finish(event: PointerEvent, activate?: () => void) {
    if (!drag || event.pointerId !== drag.pointer) return;
    const { source, target, active } = drag;
    drag = undefined;
    setDragging(undefined);
    setDrop(undefined);
    setOverlay(undefined);
    if (event.type !== "pointerup") return;
    if (!active) {
      activate?.();
      return;
    }
    if (source.kind === "space" && target?.kind === "space") {
      const result = state.spaces
        .map((space) => space.id)
        .filter((id) => id !== source.id);
      const index = result.indexOf(target.id);
      if (index < 0 || !state.spaces.some((space) => space.id === source.id))
        return;
      result.splice(index + (target.edge === "after" ? 1 : 0), 0, source.id);
      if (result.some((id, index) => id !== state.spaces[index]?.id))
        void workspaceAction({ kind: "reorderSpaces", orderedIds: result });
    } else if (source.kind === "tab" && target?.kind === "tab") {
      void workspaceAction({
        kind: "placeTab",
        tabId: source.id,
        targetTabId: target.id,
        edge: target.edge,
      });
    } else if (source.kind === "tab" && target?.kind === "into") {
      void workspaceAction({
        kind: "moveTab",
        tabId: source.id,
        targetSpaceId: target.id,
      });
    }
  }

  return (
    <Portal>
      <div
        ref={panel}
        id={props.id}
        role="dialog"
        aria-label="Spaces"
        tabindex={-1}
        class="fixed z-50 w-[20rem] rounded-xl border border-border/40 bg-popover p-1.5 text-popover-foreground shadow-lg outline-none"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            event.preventDefault();
            close();
          }
        }}
      >
        <div class="flex items-center justify-between px-1.5 pb-1.5 pt-0.5">
          <span class="text-xs font-semibold text-foreground">Spaces</span>
          <Show when={state.shortcut}>
            <Kbd class="h-5 bg-muted/70 text-[10px]">{state.shortcut}</Kbd>
          </Show>
        </div>
        <div class="-mx-0.5 max-h-[60vh] overflow-y-auto px-0.5">
          <For each={state.spaces} keyed={(space) => space.id}>
            {(space) => {
              const id = untrack(() => space().id);
              const isActive = () => state.activeId === id;
              const expanded = () => props.expanded().has(id);
              const isEditing = () => editing() === id;
              const line = () => edgeFor(drop(), "space", id);
              const moveTarget = () =>
                drop()?.kind === "into" && drop()?.id === id;
              const highlight = () =>
                dragging()?.kind === "space" && dragging()?.id === id;
              return (
                <ConnectedSpace
                  id={id}
                  view={isActive() ? state.activeView : undefined}
                >
                  {(tabs) => (
                    <div class={["relative", highlight() && "opacity-50"]}>
                      <Show when={line()}>
                        {(edge) => <DropLine edge={edge()} />}
                      </Show>
                      <div
                        data-drop="space"
                        data-space-id={id}
                        class={[
                          "group relative flex select-none items-center gap-1.5 rounded-md px-1.5 py-1.5 transition-colors",
                          moveTarget()
                            ? "bg-primary/10 ring-1 ring-inset ring-primary/40"
                            : isActive()
                              ? "bg-accent"
                              : "hover:bg-accent/50",
                        ]}
                      >
                        <button
                          type="button"
                          aria-label={expanded() ? "Collapse" : "Expand"}
                          aria-expanded={expanded() ? "true" : "false"}
                          class="flex size-4 shrink-0 items-center justify-center rounded text-muted-foreground/60 hover:text-foreground"
                          onClick={() => props.toggle(id)}
                        >
                          <Icon
                            icon={
                              expanded() ? ArrowDown01Icon : ArrowRight01Icon
                            }
                            size={13}
                            strokeWidth={2}
                          />
                        </button>
                        <SpaceAvatar space={space()} active={isActive()} />
                        <Show
                          when={isEditing()}
                          fallback={
                            <button
                              type="button"
                              aria-current={isActive() ? "true" : undefined}
                              class="min-w-0 flex-1 cursor-pointer truncate rounded text-left text-xs font-medium text-foreground outline-none focus-visible:ring-2 focus-visible:ring-primary/40"
                              onPointerDown={(event) =>
                                start(event, { kind: "space", id })
                              }
                              onPointerMove={move}
                              onPointerUp={(event) =>
                                finish(event, () => setActive(id))
                              }
                              onPointerCancel={finish}
                              onLostPointerCapture={finish}
                              onClick={(event) => {
                                if (event.detail === 0) setActive(id);
                              }}
                            >
                              {space().name}
                            </button>
                          }
                        >
                          <InlineRename
                            initial={space().name}
                            label="Rename space"
                            class="ml-0.5 flex-1"
                            onCommit={(name) => {
                              if (name)
                                void workspaceAction({
                                  kind: "renameSpace",
                                  spaceId: id,
                                  name,
                                });
                              setEditing(undefined);
                            }}
                            onCancel={() => setEditing(undefined)}
                          />
                        </Show>
                        <Show when={!isEditing()}>
                          <span class="shrink-0 px-1 text-[10px] tabular-nums text-muted-foreground/50 group-focus-within:hidden group-hover:hidden">
                            {tabs().length}
                          </span>
                          <div class="hidden shrink-0 items-center gap-0.5 group-focus-within:flex group-hover:flex">
                            <RowAction
                              icon={PencilEdit02Icon}
                              label="Rename space"
                              onClick={() => setEditing(id)}
                            />
                            <RowAction
                              icon={PlusSignIcon}
                              label="New tab"
                              onClick={() =>
                                void workspaceAction({
                                  kind: "openTab",
                                  spaceId: id,
                                  activate: false,
                                  tab: {
                                    kind: "terminal",
                                    cwd: space().root,
                                    blocks: false,
                                    private: false,
                                  },
                                })
                              }
                            />
                            <Show when={state.spaces.length > 1}>
                              <RowAction
                                icon={Delete02Icon}
                                label="Delete space"
                                destructive
                                onClick={() =>
                                  state.onClose({ kind: "space", spaceId: id })
                                }
                              />
                            </Show>
                          </div>
                        </Show>
                      </div>
                      <Show when={expanded()}>
                        <div
                          class="flex flex-col gap-px py-0.5 pl-10 pr-0.5"
                          data-drop="space"
                          data-space-id={id}
                        >
                          <For each={tabs()} keyed={(tab) => tab.id}>
                            {(tab) => (
                              <TabRow
                                tab={tab()}
                                agents={state.agents}
                                dragging={dragging()}
                                drop={drop()}
                                onStart={(event) =>
                                  start(event, {
                                    kind: "tab",
                                    id: tab().id,
                                    spaceId: id,
                                  })
                                }
                                onMove={move}
                                onEnd={finish}
                                onJump={() => jumpTo(tab().id)}
                                onClose={() =>
                                  state.onClose({
                                    kind: "tab",
                                    tabId: tab().id,
                                  })
                                }
                              />
                            )}
                          </For>
                          <Show when={tabs().length === 0}>
                            <span class="px-2 py-1 text-[10.5px] text-muted-foreground/50">
                              {dragging()?.kind === "tab"
                                ? "Drop to move here"
                                : "No tabs"}
                            </span>
                          </Show>
                        </div>
                      </Show>
                    </div>
                  )}
                </ConnectedSpace>
              );
            }}
          </For>
        </div>
        <div class="mt-1.5 border-t border-border/60 pt-1.5">
          <button
            type="button"
            onClick={createSpace}
            class="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-xs text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground"
          >
            <Icon icon={PlusSignIcon} size={14} strokeWidth={1.75} />
            <span>New space</span>
          </button>
        </div>
      </div>
      <Show when={overlay()}>
        {(pos) => (
          <div
            class="pointer-events-none fixed z-[60] rounded-md border border-border bg-popover px-2 py-1.5 text-xs font-medium shadow-lg"
            aria-hidden="true"
            style={{ left: `${pos().x}px`, top: `${pos().y}px` }}
          >
            {draggingLabel(dragging(), state)}
          </div>
        )}
      </Show>
    </Portal>
  );
}

function draggingLabel(source: Source | undefined, state: Props) {
  if (!source) return;
  if (source.kind === "space")
    return state.spaces.find((space) => space.id === source.id)?.name;
  const node = document.querySelector<HTMLElement>(
    `[data-drop="tab"][data-tab-id="${source.id}"] [data-tab-label]`,
  );
  return node?.textContent;
}

function edgeFor(
  target: Target | undefined,
  kind: "tab" | "space",
  id: number | string,
) {
  return target?.kind === kind && target.id === id ? target.edge : undefined;
}

function subtitle(tab: Tab_Serialize) {
  if (tab.kind === "terminal")
    return (
      tab.cwd?.split(/[\\/]/).filter(Boolean).slice(-2).join("/") || tab.cwd
    );
  if (tab.kind === "editor" || tab.kind === "markdown")
    return tab.path.split(/[\\/]/).filter(Boolean).at(-2);
}

function TabRow(props: {
  tab: Tab_Serialize;
  agents?: TabAgents;
  dragging: Source | undefined;
  drop: Target | undefined;
  onStart(event: PointerEvent): void;
  onMove(event: PointerEvent): void;
  onEnd(event: PointerEvent, activate?: () => void): void;
  onJump(): void;
  onClose(): void;
}) {
  return (
    <div
      data-drop="tab"
      data-tab-id={props.tab.id}
      class={[
        "group/tab relative flex select-none items-center gap-2 rounded-md px-2 py-1 transition-colors hover:bg-accent/50",
        props.dragging?.kind === "tab" &&
          props.dragging.id === props.tab.id &&
          "opacity-50",
      ]}
    >
      <Show when={edgeFor(props.drop, "tab", props.tab.id)}>
        {(edge) => <DropLine edge={edge()} />}
      </Show>
      <TabIcon tab={props.tab} agents={props.agents} />
      <button
        type="button"
        class="flex min-w-0 flex-1 cursor-pointer flex-col rounded text-left outline-none focus-visible:ring-2 focus-visible:ring-primary/40"
        onPointerDown={props.onStart}
        onPointerMove={props.onMove}
        onPointerUp={(event) => props.onEnd(event, props.onJump)}
        onPointerCancel={props.onEnd}
        onLostPointerCapture={props.onEnd}
        onClick={(event) => {
          if (event.detail === 0) props.onJump();
        }}
      >
        <span
          data-tab-label
          class="w-full truncate text-[11.5px] leading-tight"
        >
          {tabLabel(props.tab)}
        </span>
        <Show when={subtitle(props.tab)}>
          <span class="w-full truncate text-[9.5px] leading-tight text-muted-foreground/55">
            {subtitle(props.tab)}
          </span>
        </Show>
      </button>
      <button
        type="button"
        aria-label="Close tab"
        class="flex size-4 shrink-0 items-center justify-center rounded text-muted-foreground opacity-0 transition-opacity hover:bg-accent hover:text-foreground group-focus-within/tab:opacity-70 group-hover/tab:opacity-70 hover:opacity-100"
        onClick={props.onClose}
      >
        <Icon icon={Cancel01Icon} size={11} strokeWidth={2} />
      </button>
    </div>
  );
}

function DropLine(props: { edge: TabEdge }) {
  return (
    <span
      aria-hidden="true"
      class={[
        "pointer-events-none absolute inset-x-1 z-10 h-0.5 rounded-full bg-primary",
        props.edge === "before"
          ? "top-0 -translate-y-1/2"
          : "bottom-0 translate-y-1/2",
      ]}
    />
  );
}

function RowAction(props: {
  icon: typeof Delete02Icon;
  label: string;
  destructive?: boolean;
  onClick(): void;
}) {
  return (
    <button
      type="button"
      aria-label={props.label}
      title={props.label}
      onClick={props.onClick}
      class={[
        "flex size-5 items-center justify-center rounded text-muted-foreground/70 transition-colors",
        props.destructive
          ? "hover:bg-destructive/10 hover:text-destructive"
          : "hover:bg-accent hover:text-foreground",
      ]}
    >
      <Icon icon={props.icon} size={13} strokeWidth={1.75} />
    </button>
  );
}
