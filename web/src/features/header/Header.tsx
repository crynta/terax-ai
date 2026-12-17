import { WindowControls } from "@/app/WindowControls";
import type { AgentEntity, AgentsSummary } from "@/core/commands";
import { NotificationBell } from "@/features/header/NotificationBell";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import {
  CommandIcon,
  Search01Icon,
  Settings01Icon,
  SidebarLeftIcon,
} from "@hugeicons/core-free-icons";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/core/platform";
import {
  type Accessor,
  createSignal,
  type Element,
  onSettled,
  Show,
} from "solid-js";

type Props = {
  onToggleSidebar: () => void;
  onOpenCommandPalette: () => void;
  onOpenSettings: () => void;
  onActivateAgent: (tabId: number, leafId: number) => void;
  onActivateLocalAgent: () => void;
  agents?: AgentsSummary;
  agentEntities?: readonly AgentEntity[];
  spaceSwitcher?: Element;
  renderTabs: (compact: Accessor<boolean>) => Element;
  onFind?: () => void;
  searchShortcut?: string;
};

const COMPACT_WIDTH = 720;

export function Header(props: Props) {
  const [compact, setCompact] = createSignal(false);
  let root!: HTMLDivElement;
  const findLabel = () =>
    props.searchShortcut
      ? `Find in tab (${props.searchShortcut})`
      : "Find in tab";

  onSettled(() => {
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setCompact(entry.contentRect.width < COMPACT_WIDTH);
    });
    observer.observe(root);
    return () => observer.disconnect();
  });

  const notifications = () => (
    <NotificationBell
      summary={props.agents}
      entities={props.agentEntities}
      onActivate={props.onActivateAgent}
      onActivateLocal={props.onActivateLocalAgent}
    />
  );

  return (
    <div
      ref={root}
      data-tauri-drag-region=""
      class={`flex h-10 shrink-0 items-center gap-2 select-none ${IS_MAC ? "pr-2 pl-20" : "pr-0 pl-2"}`}
    >
      <div class="flex shrink-0 items-center gap-0.5">
        <Button
          onClick={() => props.onToggleSidebar()}
          title="Toggle sidebar"
          aria-label="Toggle sidebar"
          variant="ghost"
          size="icon-sm"
          class="shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <Icon icon={SidebarLeftIcon} size={18} strokeWidth={1.75} />
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={() => props.onOpenCommandPalette()}
          title="Command palette"
          aria-label="Command palette"
          class="shrink-0 gap-1.5 rounded-md px-1.5 text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <Icon icon={CommandIcon} size={14} strokeWidth={1.75} />
        </Button>
        {!IS_MAC && notifications()}
      </div>

      <span
        class={`${IS_MAC ? "mr-1.5" : "mx-1.5"} h-4 w-px shrink-0 rounded-full bg-border`}
      />

      {/* biome-ignore lint/a11y/noStaticElementInteractions: Prevent the native Reload menu on the tab strip. */}
      <div
        class="flex min-w-0 flex-1 items-center gap-2"
        onContextMenu={(event) => event.preventDefault()}
        data-tauri-drag-region=""
      >
        {props.spaceSwitcher}
        {props.renderTabs(compact)}
        <div data-tauri-drag-region="" class="h-full min-w-2 flex-1" />
      </div>

      <Button
        type="button"
        variant="ghost"
        size="sm"
        disabled={!props.onFind}
        title={findLabel()}
        aria-label="Find in tab"
        class={[
          "h-7 text-muted-foreground hover:bg-accent hover:text-foreground",
          compact()
            ? "size-7 rounded-md p-0"
            : "gap-2 rounded-full bg-muted/80 px-2.5 text-xs font-normal",
        ]}
        onClick={() => props.onFind?.()}
      >
        <Icon icon={Search01Icon} size={15} strokeWidth={1.75} />
        <Show when={!compact()}>
          Find
          <kbd class="font-sans text-[11px] empty:hidden">
            {props.searchShortcut}
          </kbd>
        </Show>
      </Button>
      {IS_MAC && notifications()}
      <Button
        variant="ghost"
        size="icon"
        class="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        onClick={() => props.onOpenSettings()}
        title="Settings"
        aria-label="Settings"
      >
        <Icon icon={Settings01Icon} size={15} strokeWidth={1.75} />
      </Button>
      {USE_CUSTOM_WINDOW_CONTROLS && (
        <>
          <span class="ml-1 h-5 w-px shrink-0 bg-border/60" />
          <WindowControls />
        </>
      )}
    </div>
  );
}
