import { WindowControls } from "@/app/WindowControls";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/core/platform";
import { Icon } from "@/ui/Icon";
import {
  AiMagicIcon,
  ChatBotIcon,
  ComputerTerminal01Icon,
  FolderGitIcon,
  Notification03Icon,
  PaintBoardIcon,
  PlugIcon,
  Settings01Icon,
  Shield01Icon,
  SourceCodeIcon,
} from "@hugeicons/core-free-icons";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  createEffect,
  createSignal,
  dynamicComponent,
  For,
  lazy,
  Loading,
  onSettled,
} from "solid-js";
import {
  isPage,
  PAGE_ALIASES,
  PAGE_GROUPS,
  PAGES,
  type PageId,
  type SettingId,
  settingEntry,
} from "./catalog";
import { LoadingNote, SettingsProvider } from "./form";
import { askLimits, NavigateContext } from "./navigation";
import { SettingsSearch } from "./SettingsSearch";

// The keyboard of the icon set has two keys and a cable, and reads as a robot.
const Keyboard = [
  [
    "path",
    {
      d: "M5 5H19C20.6569 5 22 6.34315 22 8V16C22 17.6569 20.6569 19 19 19H5C3.34315 19 2 17.6569 2 16V8C2 6.34315 3.34315 5 5 5Z",
    },
  ],
  [
    "path",
    {
      d: "M6 9H6.01M10 9H10.01M14 9H14.01M18 9H18.01M6 12H6.01M10 12H10.01M14 12H14.01M18 12H18.01M8 15.5H16",
      strokeLinecap: "round",
    },
  ],
] as const;

const pages = {
  agents: {
    icon: ChatBotIcon,
    section: lazy(() =>
      import("./AgentsSection").then((m) => ({ default: m.AgentsSection })),
    ),
  },
  notifications: {
    icon: Notification03Icon,
    section: lazy(() =>
      import("./NotificationsSection").then((m) => ({
        default: m.NotificationsSection,
      })),
    ),
  },
  projects: {
    icon: FolderGitIcon,
    section: lazy(() =>
      import("./ProjectsSection").then((m) => ({ default: m.ProjectsSection })),
    ),
  },
  privacy: {
    icon: Shield01Icon,
    section: lazy(() =>
      import("./PrivacySection").then((m) => ({ default: m.PrivacySection })),
    ),
  },
  terminal: {
    icon: ComputerTerminal01Icon,
    section: lazy(() =>
      import("./TerminalSection").then((m) => ({ default: m.TerminalSection })),
    ),
  },
  editor: {
    icon: SourceCodeIcon,
    section: lazy(() =>
      import("./EditorSection").then((m) => ({ default: m.EditorSection })),
    ),
  },
  appearance: {
    icon: PaintBoardIcon,
    section: lazy(() =>
      import("./AppearanceSection").then((m) => ({
        default: m.AppearanceSection,
      })),
    ),
  },
  shortcuts: {
    icon: Keyboard,
    section: lazy(() =>
      import("./ShortcutsSection").then((m) => ({
        default: m.ShortcutsSection,
      })),
    ),
  },
  general: {
    icon: Settings01Icon,
    section: lazy(() =>
      import("./GeneralSection").then((m) => ({ default: m.GeneralSection })),
    ),
  },
  assistant: {
    icon: AiMagicIcon,
    section: lazy(() =>
      import("./AssistantSection").then((m) => ({
        default: m.AssistantSection,
      })),
    ),
  },
  models: {
    icon: PlugIcon,
    section: lazy(() =>
      import("./ModelsSection").then((m) => ({ default: m.ModelsSection })),
    ),
  },
} satisfies Record<PageId, unknown>;

const order: PageId[] = PAGE_GROUPS.flatMap((group) => [...group.pages]);

function findPage(link: string | null): PageId | undefined {
  if (!link) return;
  const [input, task] = link.split("/");
  if (task === "limits") askLimits(true);
  return PAGE_ALIASES[input] ?? (isPage(input) ? input : undefined);
}

const settingRow = (id: string) =>
  document.querySelector<HTMLElement>(`[data-setting="${CSS.escape(id)}"]`);

/** Waits for the page to draw the row, then shows it and moves there. */
function reveal(ids: readonly string[], signal: AbortSignal) {
  const started = performance.now();
  const look = () => {
    if (signal.aborted) return;
    const row = ids.map(settingRow).find(Boolean);
    if (!row) {
      if (performance.now() - started < 4000) requestAnimationFrame(look);
      return;
    }
    row.scrollIntoView?.({ block: "center" });
    row.setAttribute("data-found", "");
    setTimeout(() => row.removeAttribute("data-found"), 1800);
    row
      .querySelector<HTMLElement>(
        "input:not([hidden]):not(:disabled), button:not(:disabled), textarea, summary",
      )
      ?.focus({ preventScroll: true });
  };
  look();
}

export function SettingsWindow() {
  const linked = findPage(new URL(location.href).searchParams.get("tab"));
  const [active, setActive] = createSignal<PageId>(linked ?? order[0]);
  const [query, setQuery] = createSignal("");
  const Section = dynamicComponent(() => pages[active()].section);
  let main!: HTMLElement;
  let looking: AbortController | undefined;

  const open = (page: PageId, setting?: string) => {
    looking?.abort();
    setQuery("");
    setActive(page);
    if (!setting || setting === page) return;
    looking = new AbortController();
    const under = setting.startsWith("shortcut:")
      ? "shortcuts"
      : settingEntry(setting as SettingId).under;
    reveal(under ? [setting, under] : [setting], looking.signal);
  };
  createEffect(active, () => {
    main.scrollTop = 0;
  });
  onSettled(() => {
    if (!isTauri()) return () => looking?.abort();
    const stop = getCurrentWebviewWindow().listen<string>(
      "terax:settings-tab",
      ({ payload }) => {
        const page = findPage(payload);
        if (page) open(page);
      },
    );
    void stop.catch(console.error);
    return () => {
      looking?.abort();
      void stop.then((fn) => fn()).catch(console.error);
    };
  });
  function navigate(event: KeyboardEvent, from: PageId) {
    // The page may still be loading, so count from the tab in focus.
    const index = order.indexOf(from);
    let next: number;
    switch (event.key) {
      case "Home":
        next = 0;
        break;
      case "End":
        next = order.length - 1;
        break;
      case "ArrowUp":
        next = (index + order.length - 1) % order.length;
        break;
      case "ArrowDown":
        next = (index + 1) % order.length;
        break;
      default:
        return;
    }
    event.preventDefault();
    open(order[next]);
    document.getElementById(`tab-${order[next]}`)?.focus();
  }
  return (
    <div class="flex h-screen overflow-hidden bg-background text-foreground select-none">
      <nav class="flex w-52 shrink-0 flex-col border-r border-border/60 bg-card/60 max-sm:w-14">
        <div
          data-tauri-drag-region
          class={["shrink-0", IS_MAC ? "h-11" : "h-3"]}
        />
        <div
          role="tablist"
          aria-label="Settings"
          aria-orientation="vertical"
          class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-2 pt-1 pb-4"
        >
          <For each={PAGE_GROUPS}>
            {(group) => (
              <div role="presentation" class="flex flex-col gap-0.5">
                <p class="px-2.5 pb-1 text-[11px] font-medium text-muted-foreground max-sm:hidden">
                  {group.label}
                </p>
                <For each={group.pages as readonly PageId[]}>
                  {(page) => (
                    <button
                      type="button"
                      role="tab"
                      id={`tab-${page}`}
                      aria-controls="settings-panel"
                      aria-selected={active() === page ? "true" : "false"}
                      aria-label={PAGES[page].label}
                      tabindex={active() === page ? 0 : -1}
                      onKeyDown={(event) => navigate(event, page)}
                      onClick={() => open(page)}
                      class="flex h-8 items-center gap-2.5 rounded-lg px-2.5 text-left text-[13px] text-muted-foreground transition-colors outline-none hover:bg-accent/50 hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/30 aria-selected:bg-accent aria-selected:font-medium aria-selected:text-foreground max-sm:justify-center max-sm:px-0"
                    >
                      <Icon
                        icon={pages[page].icon}
                        size={15}
                        strokeWidth={1.75}
                        class="shrink-0"
                      />
                      <span class="truncate max-sm:hidden">
                        {PAGES[page].label}
                      </span>
                    </button>
                  )}
                </For>
              </div>
            )}
          </For>
        </div>
      </nav>
      <div class="relative flex min-w-0 flex-1 flex-col">
        <header
          data-tauri-drag-region
          class="flex h-11 shrink-0 items-center border-b border-border/60"
        >
          <div
            data-tauri-drag-region
            class="flex min-w-0 flex-1 justify-center px-8 max-sm:px-4"
          >
            <SettingsSearch
              autofocus={!linked}
              query={query()}
              onQuery={setQuery}
              onChoose={(item) => open(item.page, item.id)}
            />
          </div>
          {USE_CUSTOM_WINDOW_CONTROLS && <WindowControls closeOnly />}
        </header>
        <main
          ref={main}
          inert={query().trim() !== ""}
          class="min-h-0 flex-1 overflow-y-auto px-8 pt-6 pb-10 [scrollbar-width:thin] max-sm:px-4 [&_[data-slot=button][data-size=sm]]:h-7 [&_[data-slot=button][data-size=sm]]:text-[12px] [&_[data-found]]:rounded-lg [&_[data-found]]:bg-accent/60"
        >
          <div
            role="tabpanel"
            id="settings-panel"
            aria-labelledby={`tab-${active()}`}
            class="mx-auto w-full max-w-160"
          >
            <NavigateContext value={open}>
              <SettingsProvider>
                <Loading fallback={<LoadingNote />}>
                  <Section />
                </Loading>
              </SettingsProvider>
            </NavigateContext>
          </div>
        </main>
      </div>
    </div>
  );
}
