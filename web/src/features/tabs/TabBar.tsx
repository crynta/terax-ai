import { tabMark } from "@/core/attention";
import type {
  TabGroup_Serialize as TabGroup,
  CloseTarget,
  OpenTab_Deserialize,
  ShortcutId,
  SpaceMeta_Serialize,
  Tab_Serialize,
} from "@/core/commands";
import {
  type DropEdge,
  dropEdge,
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
  untrack,
} from "solid-js";
import { InlineRename } from "../../ui/InlineRename";
import { reportError } from "@/app/close";
import { ProjectGlyph } from "@/ui/ProjectGlyph";
import { splitIcons } from "@/features/panes/WorkspaceCards";
import { createTabNames, workspaceRoot } from "./tabNames";
import { type TabAgents, TabDot, TabIcon, tabAgent } from "./tabPresentation";
import { tabWheelPixels } from "./tabWheel";
import { workspaceAction } from "./workspaceAction";

type Popup = {
  anchor: MenuAnchor;
  class: string;
  itemClass?: string;
  actions: () => readonly MenuAction[];
};

/** As wide as the edges of `.fade-x`. */
const FADE = 20;

export function TabBar(props: {
  tabs: readonly Tab_Serialize[];
  workspaces?: ReadonlyMap<number, TabGroup>;
  allTabs?: readonly Tab_Serialize[];
  cardId?: number;
  foregroundId?: number;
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
  canSplitOff?: (tabId: number) => boolean;
  shortcut?: (id: ShortcutId) => string;
}) {
  const menuId = createUniqueId();
  const names = createTabNames({
    tabs: () => props.tabs,
    agents: () => props.agents,
    env: () => props.spaces.find(({ id }) => id === props.spaceId)?.env,
    activeId: () => props.activeId,
    local: untrack(() => !props.workspaces),
    workspaces: () => props.workspaces,
  });
  const groupOf = (id: number) => props.workspaces?.get(id);
  const addLabel = () => (props.workspaces ? "New workspace" : "New tab");
  let newTabButton!: HTMLButtonElement;
  let scroll!: HTMLDivElement;
  let list!: HTMLDivElement;
  let drag: (TabPointerGesture & { target: HTMLElement }) | null = null;
  let previousUserSelect: string | undefined;
  let destination: HTMLElement | undefined;
  let preview: ReturnType<typeof aim> | undefined;
  let startY = 0;
  function dropTarget(
    { clientX, clientY }: PointerEvent,
    tabId: number,
  ): { card: HTMLElement; edge?: DropEdge } | undefined {
    if (!props.cardId) return;
    const hit = document.elementFromPoint?.(clientX, clientY);
    const id = hit?.closest<HTMLElement>("[data-card]")?.dataset.card;
    const card = hit
      ?.closest("[data-terminal-stack]")
      ?.querySelector<HTMLElement>(`.workspace-card[data-card="${id}"]`);
    if (!card) return;
    const own = Number(id) === props.cardId;
    const edge =
      !hit?.closest(".card-header") &&
      (!own || props.tabs.length > 1) &&
      props.canSplitOff?.(tabId)
        ? dropEdge(card.getBoundingClientRect(), clientX, clientY)
        : undefined;
    if (edge || !own) return { card, edge };
  }
  function cancelDrag(event: KeyboardEvent) {
    if (!drag || event.key !== "Escape") return;
    event.preventDefault();
    event.stopImmediatePropagation();
    endDrag(drag.pointerId);
  }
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
    if (active && scroll.clientWidth > 0) {
      // Clear of the fading edges. The ends clamp by themselves.
      const left = active.offsetLeft - FADE;
      const right = left + active.offsetWidth + 2 * FADE;
      if (left < scroll.scrollLeft) scroll.scrollLeft = left;
      else if (right > scroll.scrollLeft + scroll.clientWidth)
        scroll.scrollLeft = Math.min(left, right - scroll.clientWidth);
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
    if (!props.workspaces && !props.tabs.length) return;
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
      resize.observe(scroll);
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
    if (
      props.activeId !== tabId ||
      (props.cardId !== undefined && props.foregroundId !== tabId)
    )
      void workspaceAction({
        kind: "focusTab",
        tabId: groupOf(tabId)?.activeTabId ?? tabId,
      });
  }
  function closeTab(tabId: number) {
    props.onClose({ kind: "tab", tabId });
  }
  // What the person sees. The move is refused when the card changed since.
  const aim = (targetTabId: number, card: Element, edge?: DropEdge) => ({
    targetTabId,
    targetTabs: Array.from(
      card.querySelectorAll<HTMLElement>("[data-tab-id]"),
      (tab) => Number(tab.dataset.tabId),
    ),
    edge,
  });
  function moveToCard(tabId: number, target: ReturnType<typeof aim>) {
    void workspaceAction({ kind: "moveToCard", tabId, ...target });
  }
  function openTab(tab: OpenTab_Deserialize) {
    if (props.spaceId === null) return;
    if (tab.kind === "terminal") tab.cwd = props.terminalCwd ?? null;
    if (props.cardId !== undefined) {
      void workspaceAction({ kind: "openInCard", tabId: props.cardId, tab });
      return;
    }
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
    startY = event.clientY;
    drag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      fromId: id,
      active: false,
      target,
    };
    target.setPointerCapture?.(event.pointerId);
  }
  function gapAtX(clientX: number) {
    const cells = Array.from(list.querySelectorAll("[data-tab-id]"));
    const found = cells.findIndex((element) => {
      const rect = element.getBoundingClientRect();
      return clientX < rect.left + rect.width / 2;
    });
    if (found < 0) return props.tabs.length;
    const id = Number((cells[found] as HTMLElement).dataset.tabId);
    return props.tabs.findIndex((tab) => tab.id === id);
  }
  function move(event: PointerEvent) {
    if (!drag || drag.pointerId !== event.pointerId) return;
    if (!drag.active) {
      if (
        !tabDragStarted(drag, event.clientX) &&
        (!props.cardId || Math.abs(event.clientY - startY) < 5)
      )
        return;
      drag.active = true;
      previousUserSelect = document.body.style.userSelect;
      document.body.style.userSelect = "none";
      window.addEventListener("keydown", cancelDrag, true);
    }
    event.preventDefault();
    const target = dropTarget(event, drag.fromId);
    if (destination !== target?.card)
      destination?.removeAttribute("data-drop-card");
    destination = target?.card;
    destination?.setAttribute("data-drop-card", target?.edge ?? "");
    preview =
      target && aim(Number(target.card.dataset.card), target.card, target.edge);
    setDrop({ id: drag.fromId, gap: destination ? -1 : gapAtX(event.clientX) });
  }
  function endDrag(pointerId: number) {
    if (!drag || drag.pointerId !== pointerId) return;
    const { target } = drag;
    destination?.removeAttribute("data-drop-card");
    destination = preview = undefined;
    drag = null;
    window.removeEventListener("keydown", cancelDrag, true);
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
    // Only a real drag has one.
    const target = preview;
    endDrag(event.pointerId);
    if (target) {
      moveToCard(commit.tabId, target);
      return;
    }
    if (gap === null) {
      activate(commit.tabId);
      return;
    }
    if (
      props.cardId &&
      document.elementFromPoint &&
      !list.contains(document.elementFromPoint(event.clientX, event.clientY))
    )
      return;
    const index = props.tabs.findIndex((tab) => tab.id === commit.tabId);
    if (index >= 0 && gap !== index && gap !== index + 1)
      void workspaceAction({
        kind: props.workspaces ? "reorderWorkspaceByGap" : "reorderTabByGap",
        tabId: commit.tabId,
        gap: props.allTabs
          ? gap === props.tabs.length
            ? props.allTabs.length
            : props.allTabs.findIndex((t) => t.id === props.tabs[gap].id)
          : gap,
      });
  }
  function focusRelative(event: KeyboardEvent, id: number) {
    const tabs = props.tabs;
    const index = tabs.findIndex((tab) => tab.id === id);
    const size = tabs.length;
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
    const target = tabs[(next + size) % size];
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
    tab: () => Tab_Serialize,
    point?: { x: number; y: number },
  ) {
    const actions = () => tabActions(tab());
    if (!actions().length) return;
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

  let catalog: typeof import("./languageCatalog");
  async function openEditorLanguages(
    trigger: HTMLElement,
    actions: Popup["actions"],
    initialFocus?: "first" | "last",
  ) {
    try {
      catalog ??= await import("./languageCatalog");
    } catch (error) {
      reportError(error);
      return;
    }
    if (!trigger.isConnected) return;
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
      class: "[--menu-content-min-width:13.5rem]",
    });
  }
  function tabActions({ id, kind }: Tab_Serialize) {
    const { tabs, cardId = 0, workspaces, onClose } = props;
    const several = tabs.length > 1;
    const actions: MenuAction[] = [];
    const add = (when: unknown, ...items: MenuAction[]) => {
      if (when) actions.push(...items);
    };
    const rule = (label: string, when: unknown) =>
      add(when && actions.length, { label, kind: "separator" });
    const terminal = kind === "terminal";
    const split = cardId && several && props.canSplitOff?.(id);
    const closable = several && !groupOf(id);

    add(terminal, {
      label: "Rename",
      icon: PencilEdit02Icon,
      select: () => setEditing(id),
    });
    rule("Split actions", split);
    add(
      split,
      {
        label: "Move to right split",
        icon: splitIcons.row,
        select: () => moveToCard(id, aim(cardId, list, "right")),
      },
      {
        label: "Move to lower split",
        icon: splitIcons.col,
        select: () => moveToCard(id, aim(cardId, list, "down")),
      },
    );
    rule("Close actions", closable || !workspaces);
    add(closable, {
      label: "Close",
      icon: Cancel01Icon,
      select: () => closeTab(id),
    });
    add(
      !workspaces,
      {
        label: "Close tabs to the right",
        icon: ArrowRight01Icon,
        disabled: tabs.at(-1)?.id === id,
        select: () => onClose({ kind: "tabsToRight", anchorId: id }),
      },
      {
        label: "Close other tabs",
        icon: CancelCircleIcon,
        disabled: !several,
        select: () => onClose({ kind: "otherTabs", anchorId: id }),
      },
    );
    return actions;
  }
  const editorLanguages = (tab: Tab_Serialize) =>
    catalog.languageActions(
      tab,
      allLanguages(),
      () => setAllLanguages((previous) => !previous),
      (language) =>
        void workspaceAction({
          kind: "setOverrideLanguage",
          tabId: tab.id,
          language,
        }),
    );
  const newActions = (): MenuAction[] => [
    {
      label: "Terminal",
      shortcut: props.shortcut?.("tab.new"),
      icon: ComputerTerminal02Icon,
      select: () =>
        openTab({ kind: "terminal", blocks: false, private: false }),
    },
    {
      label: "Block terminal",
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
      label: "Private terminal",
      shortcut: props.shortcut?.("tab.newPrivate"),
      icon: IncognitoIcon,
      select: () => openTab({ kind: "terminal", blocks: false, private: true }),
    },
    {
      label: "New file",
      shortcut: props.shortcut?.("tab.newEditor"),
      icon: PencilEdit02Icon,
      disabled: !props.onNewEditor,
      select: () => props.onNewEditor?.(),
    },
    {
      label: "Web preview",
      shortcut: props.shortcut?.("tab.newPreview"),
      icon: Globe02Icon,
      select: () => openTab({ kind: "preview", url: "" }),
    },
    {
      label: "Git history",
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
      data-tauri-drag-region={props.workspaces ? "" : undefined}
      class="flex min-w-0 shrink items-center gap-0.5"
    >
      <div
        ref={scroll}
        class="fade-x min-w-0 overflow-x-auto [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
      >
        <div
          ref={list}
          role="tablist"
          aria-label={props.workspaces ? "Workspaces" : "Workspace tabs"}
          class="relative inline-flex h-7 w-max items-center gap-0.5 p-0"
        >
          <span
            aria-hidden="true"
            class={
              props.workspaces || !props.cardId
                ? "pointer-events-none absolute left-0 top-0 h-7 rounded-md bg-foreground/[0.07] shadow-sm ring-1 ring-inset ring-foreground/[0.05]"
                : "tab-line"
            }
            style={
              pill()
                ? {
                    width: `${pill()?.width}px`,
                    transform: `translateX(${pill()?.left}px)`,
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
              const group = () => groupOf(tab().id);
              const folder = () => {
                const t = tab();
                return (
                  props.workspaces && (t.kind !== "terminal" || !t.private)
                );
              };
              const iconRoot = () =>
                props.spaces.find((s) => s.id === props.spaceId)?.env.kind ===
                "local"
                  ? workspaceRoot(tab())
                  : undefined;
              const name = () => names().get(tab().id);
              const canClose = () =>
                !group() &&
                (props.tabs.length > 1 ||
                  tab().kind === "git-history" ||
                  (!!props.cardId &&
                    !!props.allTabs &&
                    props.allTabs.length > 1));
              const mark = (): ReturnType<typeof tabMark> => {
                const marks = (group()?.tabs ?? [tab().id]).map(tabMark);
                return marks?.includes("needs")
                  ? "needs"
                  : marks?.includes("new")
                    ? "new"
                    : undefined;
              };
              const preview = () => {
                const item = tab();
                return (
                  !group() &&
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
                          <Show
                            when={!props.workspaces && tab().kind === "editor"}
                          >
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
                            title={name()?.name}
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
                                tab,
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
                                openTabContext(event.currentTarget, tab);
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
                              // A session title can be a whole sentence.
                              !props.cardId &&
                                !!tabAgent(props.agents, tab()) &&
                                "!max-w-52",
                            ]}
                          >
                            <Show
                              when={folder()}
                              fallback={
                                <Show when={tab().kind !== "editor"}>
                                  <TabIcon tab={tab()} agents={props.agents} />
                                </Show>
                              }
                            >
                              <span class="relative">
                                <ProjectGlyph
                                  name={name()?.name ?? ""}
                                  root={iconRoot()}
                                />
                                <Show when={mark()}>
                                  {(m) => (
                                    <TabDot
                                      mark={m()}
                                      class="absolute -top-0.5 -right-1"
                                    />
                                  )}
                                </Show>
                              </span>
                            </Show>
                            <span class={["truncate", preview() && "italic"]}>
                              {name()?.name}
                            </span>
                            <Show when={name()?.program}>
                              {(program) => (
                                <span class="-ms-0.5 shrink-0 opacity-55">
                                  <span class="sr-only">, running </span>
                                  {program()}
                                </span>
                              )}
                            </Show>
                            <Show when={tab().kind === "editor"}>
                              <span
                                data-dirty-indicator=""
                                class="grid size-1.5 shrink-0 place-items-center"
                              >
                                <Show when={dirty()}>
                                  <span
                                    role="img"
                                    aria-label="Unsaved changes"
                                    class="size-1.5 rounded-full bg-foreground/70"
                                  />
                                </Show>
                              </span>
                            </Show>
                          </button>
                          <Show when={canClose()}>
                            <button
                              type="button"
                              tabindex={-1}
                              aria-label="Close tab"
                              class="tab-close mr-1 rounded p-0.5 opacity-0 transition-opacity hover:bg-accent hover:opacity-100 group-hover:opacity-60 group-focus-within:opacity-60"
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
                          initial={name()?.name ?? ""}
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
      </div>
      <button
        type="button"
        ref={newTabButton}
        title={addLabel()}
        aria-label={addLabel()}
        aria-haspopup={props.workspaces ? undefined : "menu"}
        disabled={props.spaceId === null}
        class={
          props.workspaces
            ? "ml-1 flex size-6 shrink-0 items-center justify-center rounded-full bg-foreground/[0.06] text-muted-foreground ring-1 ring-inset ring-foreground/[0.04] hover:bg-foreground/[0.12] hover:text-foreground"
            : "card-action"
        }
        aria-expanded={
          props.workspaces ? undefined : newTabMenuOpen() ? "true" : "false"
        }
        aria-controls={newTabMenuOpen() ? menuId : undefined}
        onClick={(event) => {
          if (props.workspaces && props.spaceId)
            void workspaceAction({
              kind: "openWorkspace",
              spaceId: props.spaceId,
              cwd: props.terminalCwd,
            });
          else openNewTabMenu(event.currentTarget);
        }}
        onKeyDown={(event) => {
          if (
            props.workspaces ||
            (event.key !== "ArrowDown" && event.key !== "ArrowUp")
          )
            return;
          event.preventDefault();
          openNewTabMenu(
            event.currentTarget,
            event.key === "ArrowUp" ? "last" : "first",
          );
        }}
      >
        <Icon icon={PlusSignIcon} size={14} strokeWidth={2} />
      </button>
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
