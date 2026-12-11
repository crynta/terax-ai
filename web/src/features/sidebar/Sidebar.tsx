import { Icon } from "@/ui/Icon";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  type ResizablePanelHandle,
} from "@/ui/resizable/Resizable";
import { FolderGitTwoIcon, FolderTreeIcon } from "@hugeicons/core-free-icons";
import type { JSX } from "@solidjs/web";
import { createSignal, For, onCleanup, Show } from "solid-js";

type SidebarView = "explorer" | "source-control";
type Explorer = { focus(): void; isFocused(): boolean };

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

export function createSidebar(explorer?: () => Explorer | undefined) {
  const storedWidth = Number.parseInt(read(widthKey) ?? "", 10);
  let width = Number.isFinite(storedWidth) ? clampWidth(storedWidth) : 260;
  let currentView: SidebarView =
    read(viewKey) === "source-control" ? "source-control" : "explorer";
  let hidden = read(collapsedKey) === "1";
  const initialWidth = hidden ? 0 : width;
  const [view, setView] = createSignal(currentView);
  const [collapsed, setCollapsed] = createSignal(hidden);
  let panel: ResizablePanelHandle | undefined;
  let focusFrame = 0;
  let widthTimer: ReturnType<typeof setTimeout> | undefined;
  let returnFocus: HTMLElement | null = null;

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

  return {
    view,
    collapsed,
    initialWidth,
    register(handle: ResizablePanelHandle) {
      panel = handle;
    },
    selectView,
    openView,
    toggle() {
      if (hidden) panel?.resize(width);
      else panel?.collapse();
    },
    cycleView(next: SidebarView) {
      if (!hidden && currentView === next) panel?.collapse();
      else openView(next);
    },
    onResize(size: number) {
      const next = size <= 0;
      if (next === hidden) return;
      hidden = next;
      setCollapsed(next);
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
    toggleExplorerFocus() {
      if (!hidden && currentView === "explorer" && explorer?.()?.isFocused()) {
        if (returnFocus?.isConnected) returnFocus.focus();
        else if (document.activeElement instanceof HTMLElement)
          document.activeElement.blur();
        returnFocus = null;
        return;
      }
      const active = document.activeElement;
      returnFocus =
        active instanceof HTMLElement && active !== document.body
          ? active
          : null;
      openView("explorer");
      cancelAnimationFrame(focusFrame);
      focusFrame = requestAnimationFrame(() => explorer?.()?.focus());
    },
  };
}

const views = [
  { id: "explorer", label: "Files", icon: FolderTreeIcon },
  { id: "source-control", label: "Git", icon: FolderGitTwoIcon },
] as const;

export function Sidebar(props: {
  controller: ReturnType<typeof createSidebar>;
  changedCount?: number;
  renderView: (view: SidebarView) => JSX.Element;
  children: JSX.Element;
}) {
  const sidebar = props.controller;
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
          <div class="terax-pane flex h-full min-h-0 flex-col">
            <Show when={sidebar.view()} keyed>
              {(view) => (
                <div class="terax-panel-in min-h-0 flex-1">
                  {props.renderView(view)}
                </div>
              )}
            </Show>
            <div class="flex h-9 shrink-0 items-stretch gap-1 border-t border-border/60 bg-foreground/[0.025] px-1.5 py-1">
              <For each={views}>
                {(view) => (
                  <button
                    type="button"
                    aria-label={view.label}
                    aria-pressed={view.id === sidebar.view() ? "true" : "false"}
                    onClick={() => sidebar.selectView(view.id)}
                    class={[
                      "group relative flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md text-[11px] font-medium outline-none transition-colors duration-[var(--dur-base)] focus-visible:ring-2 focus-visible:ring-primary/40",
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
                    <Show
                      when={
                        view.id === "source-control" &&
                        (props.changedCount ?? 0) > 0
                      }
                    >
                      <span class="inline-flex h-4 min-w-4 items-center justify-center rounded-full border border-border/60 bg-card px-1 text-[9px] font-semibold leading-none tabular-nums text-muted-foreground/95">
                        {(props.changedCount ?? 0) > 99
                          ? "99+"
                          : props.changedCount}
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
