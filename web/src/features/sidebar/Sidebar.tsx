import { Icon } from "@/ui/Icon";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  type ResizablePanelHandle,
} from "@/ui/resizable/Resizable";
import {
  AiBrowserIcon,
  FolderGitTwoIcon,
  FolderTreeIcon,
} from "@hugeicons/core-free-icons";
import type { JSX } from "@solidjs/web";
import { createSignal, For, onCleanup, Show } from "solid-js";

type SidebarView = "explorer" | "source-control" | "agents";

const widthKey = "terax.sidebar.width";
const viewKey = "terax.sidebar.view";
const collapsedKey = "terax.sidebar.collapsed";

function read(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* storage may be unavailable */
  }
}

function clampWidth(width: number) {
  return Math.min(480, Math.max(220, Math.round(width)));
}

/** What the arrows move through in a view, once it has rows. */
const LIST =
  ":is([role=tree],[role=listbox]):has([role=treeitem],[role=option]),[data-row]";

/** `leave` gives the keyboard back to the terminal or the editor. */
export function createSidebar(leave?: () => void) {
  const storedWidth = Number.parseInt(read(widthKey) ?? "", 10);
  let width = Number.isFinite(storedWidth) ? clampWidth(storedWidth) : 260;
  let currentView: SidebarView =
    views.find(({ id }) => id === read(viewKey))?.id ?? "explorer";
  let hidden = read(collapsedKey) === "1";
  const initialWidth = hidden ? 0 : width;
  const [view, setView] = createSignal(currentView);
  const [collapsed, setCollapsed] = createSignal(hidden);
  let panel: ResizablePanelHandle | undefined;
  let focusFrame = 0;
  let widthTimer: ReturnType<typeof setTimeout> | undefined;
  let returnFocus: Element | null = null;
  let content: HTMLElement | undefined;
  let opened = false;
  const inside = () => !!content?.contains(document.activeElement);

  function selectView(next: SidebarView) {
    if (next === currentView) return;
    currentView = next;
    setView(next);
    write(viewKey, next);
  }

  function openView(next: SidebarView) {
    selectView(next);
    if (hidden) panel?.resize(width);
  }

  onCleanup(() => {
    cancelAnimationFrame(focusFrame);
    if (widthTimer !== undefined) {
      clearTimeout(widthTimer);
      write(widthKey, String(width));
    }
  });

  /** Back to where the keyboard was before it came here. */
  function back() {
    cancelAnimationFrame(focusFrame);
    if (returnFocus instanceof HTMLElement && returnFocus.isConnected)
      returnFocus.focus();
    else leave?.();
    returnFocus = null;
  }

  return {
    view,
    collapsed,
    initialWidth,
    back,
    content(element: HTMLElement) {
      content = element;
    },
    register(handle: ResizablePanelHandle) {
      panel = handle;
    },
    selectView,
    openView,
    toggle() {
      if (hidden) panel?.resize(width);
      else panel?.collapse();
    },
    /** Takes the keyboard to a view. The second time everything is as before. */
    goTo(next: SidebarView) {
      if (!hidden && currentView === next && inside())
        return opened ? panel?.collapse() : back();
      const from = document.activeElement;
      if (!inside()) returnFocus = from === document.body ? null : from;
      opened = hidden;
      openView(next);
      cancelAnimationFrame(focusFrame);
      // A view that was never open loads first, and Git reads its folder again.
      let tries = 30;
      const enter = () => {
        const target = content?.querySelector<HTMLElement>(
          tries-- ? LIST : "button:enabled",
        );
        if (!inside()) target?.focus();
        if (tries >= 0) focusFrame = requestAnimationFrame(enter);
      };
      focusFrame = requestAnimationFrame(enter);
    },
    onResize(size: number) {
      const next = size <= 0;
      if (next === hidden) return;
      hidden = next;
      setCollapsed(next);
      if (next && inside()) back();
      write(collapsedKey, next ? "1" : "0");
    },
    persistWidth(isUserInteraction: boolean) {
      const next = panel?.getSize().inPixels ?? 0;
      if (!isUserInteraction || next <= 0) return;
      width = clampWidth(next);
      clearTimeout(widthTimer);
      widthTimer = setTimeout(() => {
        widthTimer = undefined;
        write(widthKey, String(width));
      }, 200);
    },
  };
}

const views = [
  { id: "explorer", label: "Files", icon: FolderTreeIcon },
  { id: "source-control", label: "Git", icon: FolderGitTwoIcon },
  { id: "agents", label: "Agents", icon: AiBrowserIcon },
] as const;

export function Sidebar(props: {
  controller: ReturnType<typeof createSidebar>;
  changedCount?: number;
  renderView: (view: SidebarView) => JSX.Element;
  children: JSX.Element;
}) {
  const sidebar = props.controller;
  const count = (view: SidebarView) =>
    (view === "source-control" && props.changedCount) || 0;
  return (
    <ResizablePanelGroup
      class="min-h-0 flex-1"
      onLayoutChanged={(_, meta) =>
        sidebar.persistWidth(meta.isUserInteraction)
      }
    >
      <ResizablePanel
        id="sidebar"
        defaultSize={sidebar.initialWidth}
        minSize={220}
        maxSize={480}
        collapsible
        collapsedSize={0}
        panelRef={sidebar.register}
        onResize={(size) => sidebar.onResize(size.inPixels)}
      >
        <div
          class="h-full min-h-0 pl-2 pr-0.5"
          inert={sidebar.collapsed()}
          aria-hidden={sidebar.collapsed() ? "true" : undefined}
        >
          {/* biome-ignore lint/a11y/noStaticElementInteractions: Escape leaves whatever is inside. */}
          <div
            ref={sidebar.content}
            data-sidebar-pane=""
            class="terax-pane flex h-full min-h-0 flex-col"
            onKeyDown={(event) => {
              // What floats over the page sends its keys here as well.
              if (
                event.key !== "Escape" ||
                event.defaultPrevented ||
                !event.currentTarget.contains(event.target)
              )
                return;
              event.preventDefault();
              sidebar.back();
            }}
          >
            <Show when={sidebar.view()} keyed>
              {(view) => (
                <div class="terax-panel-in min-h-0 flex-1">
                  {props.renderView(view)}
                </div>
              )}
            </Show>
            <div class="flex h-9 shrink-0 items-stretch gap-0.5 border-t border-border/60 bg-foreground/[0.025] px-1.5 py-1">
              <For each={views}>
                {(view) => (
                  <button
                    type="button"
                    aria-label={view.label}
                    aria-pressed={view.id === sidebar.view() ? "true" : "false"}
                    onClick={() => sidebar.selectView(view.id)}
                    class={[
                      "group relative flex flex-auto cursor-pointer items-center justify-center gap-1 rounded-md text-[11px] font-medium outline-none transition-colors duration-[var(--dur-base)] focus-visible:ring-2 focus-visible:ring-ring/50",
                      view.id === sidebar.view()
                        ? "bg-foreground/[0.07] text-foreground dark:bg-foreground/[0.09]"
                        : "text-muted-foreground hover:bg-foreground/[0.045] hover:text-foreground",
                    ]}
                  >
                    <Icon
                      icon={view.icon}
                      size={14}
                      strokeWidth={view.id === sidebar.view() ? 2 : 1.75}
                      class="shrink-0 transition-[stroke-width] duration-[var(--dur-base)]"
                    />
                    <span>{view.label}</span>
                    <Show when={count(view.id) > 0}>
                      <span class="inline-flex h-4 min-w-4 items-center justify-center rounded-full border border-border/60 bg-card px-1 text-[9px] font-semibold leading-none tabular-nums text-muted-foreground/95">
                        {count(view.id) > 99 ? "99+" : count(view.id)}
                      </span>
                    </Show>
                  </button>
                )}
              </For>
            </div>
          </div>
        </div>
      </ResizablePanel>
      <ResizableHandle
        aria-label="Sidebar width"
        class="w-1 rounded-full bg-transparent transition-colors duration-[var(--dur-fast)] after:w-4 hover:bg-border"
      />
      <ResizablePanel id="workspace" minSize="30%">
        {props.children}
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}
