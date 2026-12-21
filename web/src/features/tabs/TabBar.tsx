import type {
  CloseTarget,
  OpenTab_Deserialize,
  ShortcutId,
  SpaceMeta_Serialize,
  Tab_Serialize,
} from "@/core/commands";
import {
  finishTabPointerGesture,
  type TabPointerGesture,
  tabDragStarted,
} from "@/features/tabs/tabPointerGesture";
import { Icon } from "@/ui/Icon";
import { type MenuAction, MenuActions } from "@/ui/menu-items";
import { type MenuAnchor, MenuPopup } from "@/ui/menu-popup";
import {
  AiBrowserIcon,
  ArrowRight01Icon,
  Cancel01Icon,
  CancelCircleIcon,
  ComputerTerminal02Icon,
  GitBranchIcon,
  Globe02Icon,
  IncognitoIcon,
  PencilEdit02Icon,
  PlusSignIcon,
} from "@hugeicons/core-free-icons";
import {
  createEffect,
  createSignal,
  createUniqueId,
  For,
  onCleanup,
  onSettled,
  Show,
} from "solid-js";
import { InlineRename } from "../../ui/InlineRename";
import {
  ALL_LANGUAGES,
  EXPOSED_LANGUAGES,
  resolveDisplayName,
} from "./languageCatalog";
import { type TabAgents, TabIcon, tabLabel } from "./tabPresentation";
import { tabWheelPixels } from "./tabWheel";
import { workspaceAction } from "./workspaceAction";

type Popup = {
  anchor: MenuAnchor;
  class: string;
  itemClass?: string;
  actions: () => readonly MenuAction[];
};

export function TabBar(props: {
  tabs: readonly Tab_Serialize[];
  activeId: number | null;
  spaceId: string | null;
  spaces: readonly SpaceMeta_Serialize[];
  agents?: TabAgents;
  compact?: boolean;
  onClose: (target: CloseTarget) => void;
  terminalCwd?: string | null;
  onNewEditor?: () => void;
  onNewGitGraph?: () => void;
  onLaunchAgents?: (back: () => void, anchor: HTMLButtonElement) => void;
  onOpenNewTabMenu?: () => void;
  shortcut?: (id: ShortcutId) => string;
}) {
  const menuId = createUniqueId();
  let newTabButton!: HTMLButtonElement;
  let scroll!: HTMLDivElement;
  let list!: HTMLDivElement;
  let drag: (TabPointerGesture & { target: HTMLElement }) | null = null;
  let previousUserSelect: string | undefined;
  let observed: HTMLElement | undefined;
  const [drop, setDrop] = createSignal<{ id: number; gap: number }>();
  const [allLanguages, setAllLanguages] = createSignal(false);
  const [editing, setEditing] = createSignal<number>();
  const [popup, setPopup] = createSignal<Popup>();
  const [menuOpen, setMenuOpen] = createSignal(false);
  const menuTrigger = () => (menuOpen() ? popup()?.anchor.trigger : undefined);
  const newTabMenuOpen = () => menuOpen() && menuTrigger() === newTabButton;
  const [pill, setPill] = createSignal<{ left: number; width: number }>();
  const [pillReady, setPillReady] = createSignal(false);
  const [entered, setEntered] = createSignal<ReadonlySet<number>>();
  let initialTabsPlaced = false;
  let resize: ResizeObserver | undefined;
  let frame = 0;

  function measure() {
    const active = list.querySelector<HTMLElement>('[data-tab-active="true"]');
    if (observed !== active) {
      if (observed) resize?.unobserve(observed);
      if (active) resize?.observe(active);
      observed = active ?? undefined;
    }
    setPill(
      active
        ? { left: active.offsetLeft, width: active.offsetWidth }
        : undefined,
    );
    if (active && !frame)
      frame = requestAnimationFrame(() => setPillReady(true));
  }

  createEffect(
    () => ({ active: props.activeId, ids: props.tabs.map((tab) => tab.id) }),
    ({ ids }) => {
      measure();
      if (!initialTabsPlaced && ids.length > 0) {
        initialTabsPlaced = true;
        setEntered(new Set(ids));
      }
    },
  );
  createEffect(
    () => props.activeId,
    (id) => {
      scroll
        .querySelector<HTMLElement>(`[data-tab-id="${id}"]`)
        ?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    },
  );
  onSettled(() => {
    const wheel = (event: WheelEvent) => {
      const width = scroll.clientWidth;
      const pixels = tabWheelPixels(event, width);
      if (event.defaultPrevented || pixels === 0 || scroll.scrollWidth <= width)
        return;
      event.preventDefault();
      scroll.scrollLeft += pixels;
    };
    scroll.addEventListener("wheel", wheel, { passive: false });
    if (typeof ResizeObserver !== "undefined") {
      resize = new ResizeObserver(measure);
      resize.observe(list);
      if (observed) resize.observe(observed);
    }
    return () => {
      scroll.removeEventListener("wheel", wheel);
      resize?.disconnect();
      cancelAnimationFrame(frame);
    };
  });
  createEffect(
    () => ({ tabs: props.tabs, editingId: editing() }),
    ({ tabs, editingId }) => {
      const current = drag;
      if (
        current &&
        (editingId === current.fromId ||
          !tabs.some((tab) => tab.id === current.fromId))
      )
        endDrag(current.pointerId);
    },
  );
  onCleanup(() => {
    if (drag) endDrag(drag.pointerId);
  });

  function activate(tabId: number) {
    if (props.activeId !== tabId)
      void workspaceAction({ kind: "focusTab", tabId });
  }
  function closeTab(tabId: number) {
    props.onClose({ kind: "tab", tabId });
  }
  function openTab(tab: OpenTab_Deserialize) {
    if (props.spaceId === null) return;
    if (tab.kind === "terminal") tab.cwd = props.terminalCwd ?? null;
    void workspaceAction({
      kind: "openTab",
      spaceId: props.spaceId,
      activate: true,
      tab,
    });
  }
  function startDrag(event: PointerEvent, id: number) {
    if (event.button !== 0 || drag) return;
    const target = event.currentTarget as HTMLElement;
    drag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      fromId: id,
      active: false,
      target,
    };
    target.setPointerCapture?.(event.pointerId);
  }
  let dragMidpoints: number[] | null = null;
  function captureDragMidpoints() {
    const cells = list.querySelectorAll("[data-tab-id]");
    const midpoints: number[] = [];
    for (const element of cells) {
      const rect = element.getBoundingClientRect();
      midpoints.push(rect.left + rect.width / 2);
    }
    return midpoints;
  }
  function gapAtX(clientX: number) {
    const midpoints = dragMidpoints ?? captureDragMidpoints();
    for (let i = 0; i < midpoints.length; i++) {
      if (clientX < midpoints[i]) return i;
    }
    return midpoints.length;
  }
  function move(event: PointerEvent) {
    if (!drag || drag.pointerId !== event.pointerId) return;
    if (!drag.active) {
      if (!tabDragStarted(drag, event.clientX)) return;
      drag.active = true;
      dragMidpoints = captureDragMidpoints();
      previousUserSelect = document.body.style.userSelect;
      document.body.style.userSelect = "none";
    }
    event.preventDefault();
    const gap = gapAtX(event.clientX);
    const current = drop();
    if (!current || current.id !== drag.fromId || current.gap !== gap) {
      setDrop({ id: drag.fromId, gap });
    }
  }
  function endDrag(pointerId: number) {
    if (!drag || drag.pointerId !== pointerId) return;
    const { target } = drag;
    drag = null;
    dragMidpoints = null;
    if (target.hasPointerCapture?.(pointerId))
      target.releasePointerCapture(pointerId);
    if (previousUserSelect !== undefined) {
      document.body.style.userSelect = previousUserSelect;
      previousUserSelect = undefined;
    }
    setDrop(undefined);
  }
  function finishDrag(event: PointerEvent) {
    const commit = finishTabPointerGesture(drag, event.pointerId, event.button);
    if (!commit) return;
    const gap = commit.reorder ? gapAtX(event.clientX) : null;
    endDrag(event.pointerId);
    if (gap === null) {
      activate(commit.tabId);
      return;
    }
    const index = props.tabs.findIndex((tab) => tab.id === commit.tabId);
    if (index >= 0 && gap !== index && gap !== index + 1)
      void workspaceAction({
        kind: "reorderTabByGap",
        tabId: commit.tabId,
        gap,
      });
  }
  function focusRelative(event: KeyboardEvent, id: number) {
    const index = props.tabs.findIndex((tab) => tab.id === id);
    const size = props.tabs.length;
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? size - 1
          : event.key === "ArrowLeft"
            ? index - 1
            : event.key === "ArrowRight"
              ? index + 1
              : null;
    if (next === null) return;
    event.preventDefault();
    const target = props.tabs[(next + size) % size];
    if (target) {
      activate(target.id);
      list
        .querySelector<HTMLButtonElement>(
          `[data-tab-id="${target.id}"] [role="tab"]`,
        )
        ?.focus();
    }
  }
  function openMenu(popup: Popup) {
    setPopup(popup);
    setMenuOpen(true);
  }

  function openTabContext(
    trigger: HTMLElement,
    actions: Popup["actions"],
    point?: { x: number; y: number },
  ) {
    const bounds = trigger.getBoundingClientRect();
    openMenu({
      anchor: {
        trigger,
        x: point?.x ?? bounds.left,
        y: point?.y ?? bounds.bottom,
      },
      actions,
      class: "[--menu-content-min-width:8rem] p-1",
      itemClass: "gap-2 rounded-xl px-2.5 py-1.5 text-[13px]",
    });
  }

  function openEditorLanguages(
    trigger: HTMLElement,
    actions: Popup["actions"],
    initialFocus?: "first" | "last",
  ) {
    setAllLanguages(false);
    openMenu({
      anchor: {
        trigger,
        initialFocus,
        align: "start",
        sideOffset: 6,
        alignOffset: -4,
      },
      actions,
      class:
        "[--menu-content-max-height:18.75rem] w-48 overflow-y-auto rounded-xl border border-border/40 bg-popover p-1 shadow-lg",
      itemClass: "gap-2 rounded-lg px-2.5 py-1.5 text-xs",
    });
  }

  function openNewTabMenu(
    trigger: HTMLElement,
    initialFocus?: "first" | "last",
  ) {
    props.onOpenNewTabMenu?.();
    openMenu({
      anchor: { trigger, initialFocus, align: "start" },
      actions: newActions,
      class: "[--menu-content-min-width:11rem]",
    });
  }
  function actionsFor(tab: Tab_Serialize): MenuAction[] {
    const index = props.tabs.findIndex((entry) => entry.id === tab.id);
    const actions: MenuAction[] = [];
    if (tab.kind === "terminal") {
      actions.push({
        label: "Rename",
        icon: PencilEdit02Icon,
        select: () => setEditing(tab.id),
      });
      if (props.tabs.length > 1)
        actions.push(
          { label: "Close actions", kind: "separator" },
          {
            label: "Close",
            icon: Cancel01Icon,
            select: () => closeTab(tab.id),
          },
        );
    }
    actions.push(
      {
        label: "Close tabs to the right",
        icon: ArrowRight01Icon,
        disabled: index >= props.tabs.length - 1,
        select: () => props.onClose({ kind: "tabsToRight", anchorId: tab.id }),
      },
      {
        label: "Close other tabs",
        icon: CancelCircleIcon,
        disabled: props.tabs.length <= 1,
        select: () => props.onClose({ kind: "otherTabs", anchorId: tab.id }),
      },
    );
    return actions;
  }
  function editorLanguages(tab: Tab_Serialize): MenuAction[] {
    if (tab.kind !== "editor") return [];
    const choose = (language: string | null) => {
      void workspaceAction({
        kind: "setOverrideLanguage",
        tabId: tab.id,
        language,
      });
    };
    return [
      {
        id: "auto",
        label: "Auto Detect",
        file: tab.title,
        detail: `Mode: ${resolveDisplayName(tab.title)}`,
        checked: !tab.overrideLanguage,
        kind: "radio",
        select: () => choose(null),
      },
      {
        id: "language-toggle",
        label: allLanguages() ? "↑ Fewer languages" : "↓ All languages",
        keepOpen: true,
        class: "text-primary/60 hover:text-primary",
        select: () => setAllLanguages((previous) => !previous),
      },
      { label: "Available languages", kind: "separator" },
      ...(allLanguages() ? ALL_LANGUAGES : EXPOSED_LANGUAGES).map(
        ({ ext, name }) => ({
          id: ext,
          label: name,
          file: `dummy.${ext}`,
          checked: tab.overrideLanguage === ext,
          kind: "radio" as const,
          select: () => choose(ext),
        }),
      ),
    ];
  }
  const newActions = (): MenuAction[] => [
    {
      label: "Terminal",
      shortcut: props.shortcut?.("tab.new"),
      icon: ComputerTerminal02Icon,
      select: () =>
        openTab({ kind: "terminal", blocks: false, private: false }),
    },
    {
      label: "Blocks",
      shortcut: props.shortcut?.("tab.newBlock"),
      icon: ComputerTerminal02Icon,
      select: () => openTab({ kind: "terminal", blocks: true, private: false }),
    },
    {
      label: "Agents",
      icon: AiBrowserIcon,
      endIcon: ArrowRight01Icon,
      disabled: !props.onLaunchAgents,
      select: () =>
        props.onLaunchAgents?.(() => {
          if (newTabButton.isConnected) openNewTabMenu(newTabButton);
        }, newTabButton),
    },
    {
      label: "Privacy",
      shortcut: props.shortcut?.("tab.newPrivate"),
      icon: IncognitoIcon,
      select: () => openTab({ kind: "terminal", blocks: false, private: true }),
    },
    {
      label: "Editor",
      shortcut: props.shortcut?.("tab.newEditor"),
      icon: PencilEdit02Icon,
      disabled: !props.onNewEditor,
      select: () => props.onNewEditor?.(),
    },
    {
      label: "Preview",
      shortcut: props.shortcut?.("tab.newPreview"),
      icon: Globe02Icon,
      select: () => openTab({ kind: "preview", url: "" }),
    },
    {
      label: "Git Graph",
      icon: GitBranchIcon,
      disabled: !props.onNewGitGraph,
      select: () => props.onNewGitGraph?.(),
    },
  ];
  const showGap = (gap: number) => {
    const target = drop();
    if (target?.gap !== gap) return false;
    const index = props.tabs.findIndex((tab) => tab.id === target.id);
    return gap !== index && gap !== index + 1;
  };

  return (
    <div
      ref={scroll}
      data-tauri-drag-region
      class="min-w-0 shrink overflow-x-auto [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
    >
      <div class="flex w-max items-center gap-0.5">
        <div
          ref={list}
          role="tablist"
          aria-label="Workspace tabs"
          class="relative inline-flex h-7 w-max items-center gap-0.5 p-0"
        >
          <span
            aria-hidden="true"
            class="pointer-events-none absolute left-0 top-1/2 h-7 rounded-md bg-foreground/[0.07] shadow-sm ring-1 ring-inset ring-foreground/[0.05]"
            style={
              pill()
                ? {
                    width: `${pill()?.width}px`,
                    transform: `translate(${pill()?.left}px, -50%)`,
                    "transition-property": pillReady()
                      ? "transform, width"
                      : "none",
                    "transition-duration": "var(--dur-base)",
                    "transition-timing-function": "var(--ease-premium)",
                  }
                : { opacity: 0 }
            }
          />
          <For each={props.tabs} keyed={(tab) => tab.id}>
            {(tab, index) => {
              const active = () => tab().id === props.activeId;
              const canClose = () =>
                props.tabs.length > 1 || tab().kind === "git-history";
              const preview = () => {
                const item = tab();
                return (
                  (item.kind === "editor" || item.kind === "git-diff") &&
                  item.preview
                );
              };
              const dirty = () => {
                const item = tab();
                return item.kind === "editor" && item.dirty;
              };
              return (
                <>
                  <Show when={showGap(index())}>
                    <DropIndicator />
                  </Show>
                  <div
                    role="presentation"
                    data-tab-id={tab().id}
                    data-tab-active={active() ? "true" : undefined}
                    class={[
                      "group relative z-[1] flex h-7 shrink-0 items-center rounded-md text-xs transition-colors",
                      active()
                        ? "text-foreground"
                        : "text-muted-foreground hover:text-foreground/80",
                      drop()?.id === tab().id && "opacity-50",
                      entered() && !entered()?.has(tab().id) && "terax-tab-in",
                    ]}
                  >
                    <Show
                      when={editing() === tab().id}
                      fallback={
                        <>
                          <Show when={tab().kind === "editor"}>
                            <button
                              type="button"
                              aria-label="Editor language"
                              aria-haspopup="menu"
                              aria-expanded={
                                menuTrigger()?.dataset.tabLanguage ===
                                String(tab().id)
                                  ? "true"
                                  : "false"
                              }
                              aria-controls={
                                menuTrigger()?.dataset.tabLanguage ===
                                String(tab().id)
                                  ? menuId
                                  : undefined
                              }
                              data-tab-language={tab().id}
                              class="ms-2 flex shrink-0 items-center rounded-sm hover:ring-1 hover:ring-primary/30"
                              onClick={(event) => {
                                openEditorLanguages(event.currentTarget, () =>
                                  editorLanguages(tab()),
                                );
                              }}
                              onKeyDown={(event) => {
                                if (
                                  event.key !== "ArrowDown" &&
                                  event.key !== "ArrowUp"
                                )
                                  return;
                                event.preventDefault();
                                openEditorLanguages(
                                  event.currentTarget,
                                  () => editorLanguages(tab()),
                                  event.key === "ArrowUp" ? "last" : "first",
                                );
                              }}
                            >
                              <TabIcon tab={tab()} agents={props.agents} />
                            </button>
                          </Show>
                          <button
                            type="button"
                            role="tab"
                            aria-selected={active() ? "true" : "false"}
                            tabindex={
                              active() ||
                              (props.activeId === null && index() === 0)
                                ? 0
                                : -1
                            }
                            onPointerDown={(event) =>
                              startDrag(event, tab().id)
                            }
                            onPointerMove={move}
                            onPointerUp={finishDrag}
                            onPointerCancel={(event) =>
                              endDrag(event.pointerId)
                            }
                            onLostPointerCapture={(event) =>
                              endDrag(event.pointerId)
                            }
                            onMouseDown={(event) => {
                              if (event.button <= 1) event.preventDefault();
                              // Some webviews never send auxclick for a middle press.
                              if (event.button === 1 && canClose())
                                closeTab(tab().id);
                            }}
                            onClick={(event) => {
                              if (event.detail === 0) activate(tab().id);
                            }}
                            onDblClick={() => {
                              if (preview())
                                void workspaceAction({
                                  kind: "pinTab",
                                  tabId: tab().id,
                                });
                            }}
                            onContextMenu={(event) => {
                              event.preventDefault();
                              const usePointer =
                                event.clientX !== 0 || event.clientY !== 0;
                              openTabContext(
                                event.currentTarget,
                                () => actionsFor(tab()),
                                usePointer
                                  ? { x: event.clientX, y: event.clientY }
                                  : undefined,
                              );
                            }}
                            onKeyDown={(event) => {
                              if (
                                event.key === "ContextMenu" ||
                                (event.key === "F10" && event.shiftKey)
                              ) {
                                event.preventDefault();
                                openTabContext(event.currentTarget, () =>
                                  actionsFor(tab()),
                                );
                              } else focusRelative(event, tab().id);
                            }}
                            class={[
                              "flex h-full min-w-0 items-center gap-1.5 rounded-md py-1 font-medium whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
                              props.compact
                                ? "max-w-48 px-1.5"
                                : canClose()
                                  ? "max-w-80 ps-2 pe-1"
                                  : "max-w-80 px-2",
                              tab().kind === "editor" && "ps-1.5",
                            ]}
                          >
                            <Show when={tab().kind !== "editor"}>
                              <TabIcon tab={tab()} agents={props.agents} />
                            </Show>
                            <span class={["truncate", preview() && "italic"]}>
                              {tabLabel(tab())}
                            </span>
                            <Show when={dirty()}>
                              <span
                                role="img"
                                aria-label="Unsaved changes"
                                class="size-1.5 shrink-0 rounded-full bg-foreground/70"
                              />
                            </Show>
                          </button>
                          <Show when={canClose()}>
                            <button
                              type="button"
                              tabindex={-1}
                              aria-label="Close tab"
                              class="mr-1 rounded p-0.5 opacity-0 transition-opacity hover:bg-accent hover:opacity-100 group-hover:opacity-60 group-focus-within:opacity-60"
                              onClick={() => closeTab(tab().id)}
                            >
                              <Icon
                                icon={Cancel01Icon}
                                size={11}
                                strokeWidth={2}
                              />
                            </button>
                          </Show>
                        </>
                      }
                    >
                      <div class="flex h-7 items-center gap-1.5 rounded-md bg-accent px-2 text-foreground">
                        <TabIcon tab={tab()} agents={props.agents} />
                        <InlineRename
                          initial={tabLabel(tab())}
                          label="Rename tab"
                          class="w-28"
                          onCommit={(title) => {
                            void workspaceAction({
                              kind: "renameTab",
                              tabId: tab().id,
                              title,
                            });
                            setEditing(undefined);
                          }}
                          onCancel={() => setEditing(undefined)}
                        />
                      </div>
                    </Show>
                  </div>
                </>
              );
            }}
          </For>
          <Show when={showGap(props.tabs.length)}>
            <DropIndicator />
          </Show>
        </div>
        <button
          type="button"
          ref={newTabButton}
          title="New tab"
          aria-label="New tab"
          aria-haspopup="menu"
          disabled={props.spaceId === null}
          class="ml-1 flex size-6 shrink-0 items-center justify-center rounded-full bg-foreground/[0.06] text-muted-foreground ring-1 ring-inset ring-foreground/[0.04] hover:bg-foreground/[0.12] hover:text-foreground"
          aria-expanded={newTabMenuOpen() ? "true" : "false"}
          aria-controls={newTabMenuOpen() ? menuId : undefined}
          onClick={(event) => openNewTabMenu(event.currentTarget)}
          onKeyDown={(event) => {
            if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
            event.preventDefault();
            openNewTabMenu(
              event.currentTarget,
              event.key === "ArrowUp" ? "last" : "first",
            );
          }}
        >
          <Icon icon={PlusSignIcon} size={14} strokeWidth={2} />
        </button>
      </div>
      <MenuPopup
        id={menuId}
        anchor={menuOpen() ? popup()?.anchor : undefined}
        class={popup()?.class}
        onClose={() => setMenuOpen(false)}
        onExit={() => setPopup(undefined)}
      >
        {() => (
          <MenuActions
            actions={() => popup()?.actions() ?? []}
            itemClass={popup()?.itemClass}
          />
        )}
      </MenuPopup>
    </div>
  );
}

function DropIndicator() {
  return (
    <span
      aria-hidden="true"
      class="pointer-events-none z-10 h-5 w-0.5 shrink-0 rounded-full bg-primary"
    />
  );
}
