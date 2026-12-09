import { WindowControls } from "@/app/WindowControls";
import { Icon } from "@/ui/Icon";
import {
  AiScanIcon,
  InformationCircleIcon,
  KeyboardIcon,
  PaintBoardIcon,
  Settings01Icon,
  SourceCodeIcon,
  UserMultiple02Icon,
} from "@hugeicons/core-free-icons";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/core/platform";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  createSignal,
  dynamicComponent,
  For,
  lazy,
  Loading,
  onSettled,
} from "solid-js";
import { SettingsProvider } from "./form";
import { GeneralSection } from "./GeneralSection";

const tabs = [
  {
    id: "general",
    label: "General",
    icon: Settings01Icon,
    section: GeneralSection,
  },
  {
    id: "editor",
    label: "Editor",
    icon: SourceCodeIcon,
    section: lazy(() =>
      import("./EditorSection").then((m) => ({ default: m.EditorSection })),
    ),
  },
  {
    id: "themes",
    label: "Themes",
    icon: PaintBoardIcon,
    section: lazy(() =>
      import("./ThemesSection").then((m) => ({ default: m.ThemesSection })),
    ),
  },
  {
    id: "shortcuts",
    label: "Shortcuts",
    icon: KeyboardIcon,
    section: lazy(() =>
      import("./ShortcutsSection").then((m) => ({
        default: m.ShortcutsSection,
      })),
    ),
  },
  {
    id: "models",
    label: "Models",
    icon: AiScanIcon,
    section: lazy(() =>
      import("./ModelsSection").then((m) => ({ default: m.ModelsSection })),
    ),
  },
  {
    id: "agents",
    label: "Agents",
    icon: UserMultiple02Icon,
    section: lazy(() =>
      import("./AgentsSection").then((m) => ({ default: m.AgentsSection })),
    ),
  },
  {
    id: "about",
    label: "About",
    icon: InformationCircleIcon,
    section: lazy(() =>
      import("./AboutSection").then((m) => ({ default: m.AboutSection })),
    ),
  },
] as const;
function findTab(input: string | null) {
  const id = input === "ai" || input === "connections" ? "models" : input;
  return tabs.find((t) => t.id === id);
}

export function SettingsWindow() {
  const [active, setActive] = createSignal(
    findTab(new URL(location.href).searchParams.get("tab")) ?? tabs[0],
  );
  const Section = dynamicComponent(() => active().section);
  onSettled(() => {
    if (!isTauri()) return;
    const stop = getCurrentWebviewWindow().listen<string>(
      "terax:settings-tab",
      ({ payload }) => {
        const tab = findTab(payload);
        if (tab) setActive(tab);
      },
    );
    void stop.catch(console.error);
    return () => {
      void stop.then((fn) => fn()).catch(console.error);
    };
  });
  function navigate(event: KeyboardEvent) {
    const index = tabs.indexOf(active());
    let next: number;
    switch (event.key) {
      case "Home":
        next = 0;
        break;
      case "End":
        next = tabs.length - 1;
        break;
      case "ArrowLeft":
        next = (index + tabs.length - 1) % tabs.length;
        break;
      case "ArrowRight":
        next = (index + 1) % tabs.length;
        break;
      default:
        return;
    }
    event.preventDefault();
    const tab = tabs[next];
    setActive(tab);
    document.getElementById(`tab-${tab.id}`)?.focus();
  }
  return (
    <div class="flex h-screen flex-col overflow-hidden bg-background text-foreground select-none">
      <header
        data-tauri-drag-region
        class={[
          "flex h-11 shrink-0 items-center border-b border-border/60 bg-card/60",
          IS_MAC ? "pr-3 pl-22" : "pr-0 pl-3",
        ]}
      >
        <div data-tauri-drag-region class="flex flex-1 items-center">
          <div
            role="tablist"
            aria-label="Settings"
            class="mx-auto inline-flex h-9 items-center justify-center rounded-full bg-muted/40 px-2 text-muted-foreground"
          >
            <For each={tabs}>
              {(tab) => (
                <button
                  type="button"
                  role="tab"
                  id={`tab-${tab.id}`}
                  aria-controls="settings-panel"
                  aria-selected={active() === tab ? "true" : "false"}
                  tabindex={active() === tab ? 0 : -1}
                  onKeyDown={navigate}
                  onClick={() => setActive(tab)}
                  class="relative inline-flex h-6 flex-1 items-center justify-center gap-1.5 rounded-full border border-transparent px-2.5 py-1 text-[11.5px] font-medium whitespace-nowrap text-foreground/60 transition-colors hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50 aria-selected:bg-background aria-selected:text-foreground dark:text-muted-foreground dark:aria-selected:bg-input/30 dark:aria-selected:text-foreground"
                >
                  <Icon icon={tab.icon} size={16} strokeWidth={1.75} />
                  <span>{tab.label}</span>
                </button>
              )}
            </For>
          </div>
        </div>
        {USE_CUSTOM_WINDOW_CONTROLS && <WindowControls closeOnly />}
      </header>
      <main class="min-h-0 flex-1 overflow-y-auto px-8 pt-6 pb-7 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        <div
          role="tabpanel"
          id="settings-panel"
          aria-labelledby={`tab-${active().id}`}
          class="mx-auto w-full max-w-160"
        >
          <SettingsProvider>
            <Loading
              fallback={
                <p role="status" class="text-[12px] text-muted-foreground">
                  Loading…
                </p>
              }
            >
              <Section />
            </Loading>
          </SettingsProvider>
        </div>
      </main>
    </div>
  );
}
