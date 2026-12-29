import { reportError } from "@/app/close";
import { folderChanges } from "@/app/folderChanges";
import { NewFileDialog } from "@/app/NewFileDialog";
import { providerAvailability } from "@/app/providerAvailability";
import { repositorySummary } from "@/app/repositorySummary";
import {
  AfterFirstShow,
  AgentsView,
  FileExplorer,
  GitDiffPane,
  GitHistoryPane,
  SourceControlPanel,
} from "@/app/repositoryViews";
import { createTabSwitcher, TabSwitcherHud } from "@/app/TabSwitcher";
import { installThemeEditing } from "@/app/theme-editing/themeEditBridge";
import { createWindowLifecycle } from "@/app/windowLifecycle";
import { markTabs } from "@/core/attention";
import {
  type AgentEntity_Serialize,
  type Attachment,
  type Attention_Serialize,
  type Card,
  commands,
  type Notice_Serialize,
  type OpenTab_Deserialize,
  type PaneAction_Deserialize,
  type Settings_Serialize,
  type Tab,
  type Tab_Serialize,
  type UpdaterSnapshot_Serialize,
  type WorkspaceCommand_Deserialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { IS_WINDOWS, KEY_SEP } from "@/core/platform";
import { useStateStreamToken, useTopic } from "@/core/state";
import { workspaceTopics } from "@/core/workspace";
import { createAgentDecisionReadiness, loadUsageChip } from "@/features/agents";
import { loadBenchBridge } from "@/features/bench";
import { loadChatIntegrations, loadChatSurface } from "@/features/chat";
import { installControlBridge } from "@/features/control";
import type { InlineCompletionProvider } from "@/features/editor";
import { editorRegistry } from "@/features/editor";
import type { FileExplorerHandle } from "@/features/explorer";
import { AgentMark, Header } from "@/features/header";
import { activeTerminalCwd, WorkspaceInputBar } from "@/features/input-bar";
import { LspProvider, loadLspStatusPill } from "@/features/lsp";
import { loadWorkspacePalette } from "@/features/palette";
import {
  capturePaneBounds,
  createEditorOpener,
  createPaneRuntime,
  PaneContent,
  type PaneContentData,
  type PaneContentRegistry,
  PaneTree,
  paneLeafIds,
} from "@/features/panes";
import {
  CardHeaders,
  cardStyle,
  createCardLayout,
} from "@/features/panes/WorkspaceCards";
import { previewRegistry } from "@/features/preview";
import {
  closeReview,
  loadReviewCard,
  reviewDoor,
  reviewTarget,
} from "@/features/review";
import {
  installShortcuts,
  type ShortcutHandlers,
  shellShortcutDisabled,
  shortcutLabel,
  tabDigit,
} from "@/features/shortcuts";
import { createSidebar, Sidebar } from "@/features/sidebar";
import { SpaceSwitcher } from "@/features/spaces";
import { StatusBar } from "@/features/statusbar";
import {
  loadAgentLauncher,
  TabBar,
  workspaceDirectory,
  workspaceTabs,
} from "@/features/tabs";
import type { createTerminalFeature } from "@/features/terminal";
import {
  loadTerminalDiagnostics,
  terminalDiagnosticsEnabled,
} from "@/features/terminal";
import { loadUpdaterNotice } from "@/features/updater";
import { loadWelcome } from "@/features/welcome";
import { Dialog } from "@/ui/dialog";
import { toast } from "@/ui/toast";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { homeDir } from "@tauri-apps/api/path";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  Loading,
  lazy,
  onSettled,
  Show,
} from "solid-js";

const LspStatusPill = lazy(loadLspStatusPill, {
  export: "LspStatusPill",
});

const AgentLauncher = lazy(loadAgentLauncher, { export: "AgentLauncher" });
const AgentLauncherPopover = lazy(() => import("@/ui/AnchoredPopover"));
const ChatSurface = lazy(loadChatSurface);
const UsageChip = lazy(loadUsageChip, { export: "UsageChip" });
const CloseDialog = lazy(() => import("@/app/CloseDialog"), {
  export: "CloseDialog",
});
const Voice = lazy(() => import("@/features/dictation"), { export: "Voice" });
const Welcome = lazy(loadWelcome);
const Notices = lazy(() => import("@/app/Notices"));
const UpdaterNotice = lazy(loadUpdaterNotice, { export: "UpdaterNotice" });
const WorkspacePalette = lazy(loadWorkspacePalette);
const ReviewCard = lazy(loadReviewCard);
const BenchBridge = __TERAX_BENCH__ ? lazy(loadBenchBridge) : null;

function filePath(tab?: Tab_Serialize) {
  if (tab?.kind === "editor" || tab?.kind === "markdown") return tab.path;
  if (tab?.kind !== "git-diff" && tab?.kind !== "git-commit-file") return null;
  return /^([A-Za-z]:|\/|\\)/.test(tab.path)
    ? tab.path
    : `${tab.repoRoot.replace(/[\\/]+$/, "")}/${tab.path}`;
}

async function runPaneAction(action: () => void | Promise<void>) {
  try {
    await action();
  } catch (error) {
    reportError(error);
  }
}

export function App(props: {
  registry?: PaneContentRegistry;
  terminals?: typeof createTerminalFeature;
  completeInline?: InlineCompletionProvider;
  reviewWrite?: (approvalId: string, approved: boolean) => Promise<void>;
}) {
  const native = isTauri();
  const { workspace, space } = workspaceTopics(native);
  installThemeEditing({ native, workspace, space, reportError });
  const prefs = native
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;
  if (native && terminalDiagnosticsEnabled()) {
    void loadTerminalDiagnostics()
      .then(({ installTerminalDiagnostics }) =>
        installTerminalDiagnostics(
          () => prefs?.value?.terminalRenderer ?? "auto",
        ),
      )
      .catch(reportError);
  }
  const entities = native
    ? (useTopic("agents") as { value?: Record<string, AgentEntity_Serialize> })
    : undefined;
  const attention = native
    ? (useTopic("attention") as { value?: Attention_Serialize })
    : undefined;
  createEffect(() => attention?.value?.lines ?? [], markTabs);
  const updater = native
    ? (useTopic("updater") as { value?: UpdaterSnapshot_Serialize })
    : undefined;
  const notices = native
    ? (useTopic("notices") as { value?: Notice_Serialize[] })
    : undefined;
  const meta = createMemo(() =>
    workspace()?.spaces.find((s) => s.id === workspace()?.activeId),
  );
  const environmentKey = createMemo(() => {
    const env = meta()?.env;
    return env?.kind === "wsl" ? `wsl:${env.distro}` : env?.kind;
  });
  const environment = createMemo<WorkspaceEnv | undefined>(() => {
    const key = environmentKey();
    return key === "local"
      ? { kind: "local" }
      : key
        ? { kind: "wsl", distro: key.slice(4) }
        : undefined;
  });
  const active = createMemo(() =>
    space()?.tabs.find((tab) => tab.id === space()?.activeTabId),
  );
  const strips = createMemo(() => workspaceTabs(space()));
  const cardTree = createMemo(() => {
    const current = strips().current,
      tab = active();
    if (!tab) return;
    return (
      current?.layout ?? {
        kind: "card" as const,
        tabs: current?.tabs ?? [tab.id],
        activeTabId: tab.id,
      }
    );
  });
  const cards = createCardLayout(cardTree, () => active()?.id);
  const splitLayout = () => cardTree()?.kind === "split";
  const paneRuntime = createPaneRuntime(active, () => meta()?.id);
  if (native) {
    installControlBridge({
      ready: () => workspace()?.activeId != null,
      navigate: paneRuntime.navigateEditor,
    });
  }
  const cwd = createMemo(() => activeTerminalCwd(active()));
  const activeTerminal = () => {
    const tab = active();
    return tab?.kind === "terminal" ? tab : undefined;
  };
  const blockTab = () => !!activeTerminal()?.blocks;
  const [resolvedHome, setHome] = createSignal<{
    env: WorkspaceEnv;
    path: string;
  }>();
  // The new workspace can render before effects for the previous one clean up.
  const home = createMemo(() => {
    const value = resolvedHome();
    return value && value.env === environment() ? value.path : null;
  });
  const [zen, setZen] = createSignal(false);
  const streamToken = native ? useStateStreamToken() : undefined;
  createAgentDecisionReadiness(
    () =>
      !!streamToken?.() && !!entities?.value && !!attention?.value && !zen(),
  );
  const [overview, setOverview] = createSignal(false);
  const [palette, setPalette] = createSignal<
    "commands" | "files" | "content" | null
  >(null);
  const [dialog, setDialog] = createSignal<
    | { kind: "editor"; cardId?: number; cwd?: string | null }
    | {
        kind: "agents";
        back?: () => void;
        anchor?: HTMLButtonElement;
        /** One session in this folder, instead of the one on screen. */
        cwd?: string | null;
        cardId?: number;
      }
    | null
  >(null);
  createEffect(
    () => {
      const id = dialog()?.cardId;
      return id !== undefined && !cards.shown(id);
    },
    (stale) => {
      if (stale) setDialog(null);
    },
  );
  const editorDialog = () => {
    const current = dialog();
    return current?.kind === "editor" ? current : null;
  };
  const agentLaunchDialog = () => {
    const current = dialog();
    return current?.kind === "agents" ? current : null;
  };
  function launchAgents(back?: () => void, anchor?: HTMLButtonElement) {
    setDialog({ kind: "agents", back, anchor });
  }
  const changes = reviewDoor({
    folder: () => cwd() ?? root(),
    tab: active,
    pane: paneRuntime.terminal,
    agents: () => entities?.value,
  });
  // The pane itself, not its search field. Without one the tab takes the keyboard.
  const focusPane = () => {
    const pane = paneRuntime.terminal() ?? paneRuntime.editor();
    if (pane?.search) pane.search.focus();
    else surface.querySelector<HTMLElement>("[aria-selected=true]")?.focus();
  };
  const toggleReview = () => {
    if (!reviewTarget()) return changes.open();
    closeReview();
    focusPane();
  };
  const [chatOpen, setChatOpen] = createSignal(false);
  // Loaded by its first use, then kept, so a running answer goes on.
  const [chatLoaded, setChatLoaded] = createSignal(false);
  const [selection, setSelection] =
    createSignal<Extract<Attachment, { kind: "selection" }>>();
  const providers = providerAvailability(
    native,
    () => prefs?.value,
    reportError,
  );
  const [chatStatus, setChatStatus] = createSignal<{
    label: string;
    error?: boolean;
  }>();
  // Counts the times a person asked for it. A permission request only shows it:
  // the next key still belongs to where they type.
  const [asked, setAsked] = createSignal(0);
  const showChat = () => {
    setChatLoaded(true);
    setChatOpen(true);
  };
  const openChat = () => {
    showChat();
    setAsked((count) => count + 1);
  };
  const closeChat = () => {
    setChatOpen(false);
    if (!blockTab()) focusPane();
  };
  const toggleChat = () => (chatOpen() ? closeChat() : openChat());
  function privateTerminal() {
    const tab = active();
    return tab?.kind === "terminal" && tab.private;
  }

  const [visible, setVisible] = createSignal(
    new Map<number, readonly number[]>(),
  );
  function visibleLeaves(id: number, leaves: readonly number[]) {
    setVisible((current) => {
      if (!leaves.length && !current.has(id)) return current;
      const next = new Map(current);
      if (leaves.length) next.set(id, leaves);
      else next.delete(id);
      return next;
    });
  }
  const [attachment, setAttachment] = createSignal<string>();
  function attachFile(path: string) {
    if (privateTerminal()) return;
    setAttachment(path);
    openChat();
  }
  let explorer: FileExplorerHandle | undefined;
  let pendingSearch = false;
  let explorerSearch: (() => void) | undefined;
  function registerExplorerSearch(focus: () => void) {
    explorerSearch = focus;
    if (pendingSearch) {
      pendingSearch = false;
      focus();
    }
    return () => {
      if (explorerSearch === focus) explorerSearch = undefined;
    };
  }
  let surface!: HTMLDivElement;
  let focusSearch: (() => void) | undefined;
  const sidebar = createSidebar(() => focusPane());
  const directory = (tab?: Tab) =>
    workspaceDirectory(
      space(),
      tab,
      environment()?.kind === "local" && IS_WINDOWS,
    );
  const root = createMemo(() => directory(active()) ?? meta()?.root ?? home());
  const explorerActiveFile = createMemo(() => {
    const tab = active();
    return tab?.kind === "editor" || tab?.kind === "markdown" ? tab.path : null;
  });
  const hasGitTab = createMemo(
    () => !!space()?.tabs.some((tab) => "repoRoot" in tab && !!tab.repoRoot),
  );
  const repository = repositorySummary({
    native,
    spaceId: () => meta()?.id,
    env: environment,
    root,
    cwd,
    tab: active,
    hasGitTab,
    sidebar: () =>
      sidebar.view() === "source-control" ? "source-control" : "explorer",
    collapsed: sidebar.collapsed,
    decorations: () => prefs?.value?.explorerGitDecorations ?? true,
  });
  const repo = repository.summary;
  const here = folderChanges({
    native,
    folder: () => cwd() ?? root(),
    env: environment,
  });
  createEffect(environment, (env) => {
    let current = true;
    if (native && env) {
      const read =
        env.kind === "wsl" ? commands.wslHome(env.distro) : homeDir();
      void read
        .then((path) => {
          if (current) setHome({ env, path: path.replaceAll("\\", "/") });
        })
        .catch((error) => {
          if (current) reportError(error);
        });
    }
    return () => {
      current = false;
    };
  });
  const act = (command: WorkspaceCommand_Deserialize) => {
    void commands.workspaceCommand(command).catch(reportError);
  };
  const pane = (action: PaneAction_Deserialize) => {
    const tab = active();
    if (tab?.kind === "terminal")
      void commands.workspacePane(tab.id, action).catch(reportError);
  };
  function focusCard(tabId: number) {
    if (active()?.id !== tabId) act({ kind: "focusTab", tabId });
  }
  function splitCard(tabId: number, direction: "row" | "col") {
    const tab = space()?.tabs.find((t) => t.id === tabId);
    // Four at most. One more is not an error, there is just no room.
    if (!tab || !canSplit() || panesIn([tabId]) >= 4) return;
    if (tab.kind === "terminal" && (tab.private || tab.tree.kind === "split")) {
      void commands
        .workspacePane(tabId, { kind: "split", direction })
        .catch(reportError);
      return;
    }
    cards.setMax(undefined);
    act({
      kind: "splitCard",
      tabId,
      direction,
      cwd: directory(tab) ?? meta()?.root ?? home(),
    });
  }
  const split = (direction: "row" | "col") => {
    const tab = active();
    if (tab) splitCard(tab.id, direction);
  };
  const cycle = (forward: boolean) => {
    const tab = active();
    if (tab && splitLayout()) {
      act({ kind: "cycleCard", tabId: tab.id, forward });
    } else pane({ kind: "cycle", forward });
  };
  function open(tab: OpenTab_Deserialize) {
    const id = meta()?.id;
    if (id) act({ kind: "openTab", spaceId: id, tab, activate: true });
  }
  function terminal(blocks = false, privateTab = false) {
    open({ kind: "terminal", cwd: root(), blocks, private: privateTab });
  }
  function activateAgent(tabId: number, leafId: number) {
    return commands
      .workspaceCommand({ kind: "focusTab", tabId })
      .then(() => commands.workspacePane(tabId, { kind: "focus", leafId }))
      .catch(reportError);
  }
  const [landing, setLanding] = createSignal<number>();
  const land = async (tabId: number, leafId: number) => {
    await activateAgent(tabId, leafId);
    setLanding(leafId);
    setTimeout(() => setLanding(undefined), 2000);
  };
  createEffect(
    () =>
      landing() !== undefined && activeTerminal()?.activeLeafId === landing()
        ? paneRuntime.terminal()
        : undefined,
    (terminal) => {
      if (!terminal) return;
      setLanding(undefined);
      terminal.toEnd?.();
    },
  );
  const unread = createMemo(
    () =>
      !!attention?.value?.lines.some(
        ({ group, target }) => group === "new" && target.kind === "pane",
      ),
  );
  createEffect(unread, (on) => {
    if (!on) return;
    let stop: (() => void) | undefined;
    let gone = false;
    void import("@/features/agents/lib/reading").then(({ watchReading }) => {
      if (!gone)
        stop = watchReading({
          lines: () => attention?.value?.lines ?? [],
          leafId: () => activeTerminal()?.activeLeafId,
          atEnd: () => !!paneRuntime.terminal()?.atEnd?.(),
        });
    });
    return () => {
      gone = true;
      stop?.();
    };
  });
  let forYou: ((session?: string) => void) | undefined;
  const { close } = createWindowLifecycle({
    disposeLeaves: (ids) => terminalFeature?.dispose(ids),
    activeTab: active,
    root,
    assistantVisible: chatOpen,
    visiblePaneIds: () => {
      const current = visible();
      const ids = cards.layout()?.rects;
      if (!ids) return;
      return (space()?.tabs ?? []).flatMap((tab) =>
        tab.kind === "terminal" && cards.shown(tab.id)
          ? (current.get(tab.id) ?? paneLeafIds(tab.tree))
          : [],
      );
    },
    activateAgent: (notification) => {
      if (notification.source === "local") openChat();
      else if (notification.tabId != null)
        void activateAgent(notification.tabId, notification.leafId);
    },
  });
  const editorSpaces = createMemo(
    () =>
      new Map(
        (workspace()?.openEditors ?? []).map(
          ({ spaceId, tab }) => [tab.id, spaceId] as const,
        ),
      ),
  );
  function bar(top: boolean, compact?: () => boolean, card?: () => Card) {
    const tabs = createMemo(() =>
      top
        ? strips().top
        : (space()?.tabs ?? []).filter((t) => card?.().tabs.includes(t.id)),
    );
    const selected = () => tabs().find((t) => t.id === card?.().activeTabId);
    const origin = () => ({
      cardId: card?.().activeTabId,
      cwd: directory(selected()) ?? meta()?.root ?? home(),
    });
    return (
      <TabBar
        tabs={tabs()}
        cardId={card?.().activeTabId}
        foregroundId={active()?.id}
        workspaces={top ? strips().groups : undefined}
        allTabs={top ? undefined : space()?.tabs}
        activeId={top ? strips().active : (card?.().activeTabId ?? null)}
        spaceId={meta()?.id ?? null}
        spaces={workspace()?.spaces ?? []}
        agents={entities?.value}
        compact={compact?.()}
        onClose={close.request}
        terminalCwd={
          top
            ? (meta()?.root ?? home())
            : (directory(selected()) ?? meta()?.root ?? home())
        }
        shortcut={(id) => shortcut(id).split(" ").join(KEY_SEP)}
        canSplitOff={(id) => panesWithout(id) + panesIn([id]) <= 4}
        onNewEditor={() => setDialog({ kind: "editor", ...origin() })}
        onLaunchAgents={(back, anchor) =>
          setDialog({ kind: "agents", back, anchor, ...origin() })
        }
        onOpenNewTabMenu={() => {
          if (agentLaunchDialog()?.anchor) setDialog(null);
        }}
        onNewGitGraph={() => {
          const target = origin();
          void openGitHistory(target.cwd, target.cardId).catch(reportError);
        }}
      />
    );
  }
  const panels = createMemo(() => {
    const tabs = space()?.tabs ?? [];
    const currentIds = new Set(tabs.map((tab) => tab.id));
    return [
      ...tabs,
      ...(workspace()?.openEditors ?? [])
        .filter(({ tab }) => !currentIds.has(tab.id))
        .map(({ tab }) => tab),
    ];
  });
  const openEditor = createEditorOpener({
    spaceId: () => meta()?.id,
    root,
    env: environment,
    active,
    editor: paneRuntime.editor,
  });
  const previews = previewRegistry({
    spaceId: () => meta()?.id,
    workspace: environment,
    root: directory,
  });
  async function openPaletteFile(path: string, line?: number, column?: number) {
    if (line !== undefined) return openEditor(path, line, column);
    const paletteRoot = root();
    const env = environment();
    const tabId = await previews.openFile(path);
    if (tabId != null && paletteRoot && env)
      await commands.paletteRecordRecentFile(paletteRoot, path, env);
  }
  const terminalFeature = props.terminals?.({
    space,
    spaceId: () => meta()?.id,
    environment,
    close: close.request,
    beginEditorNavigation: paneRuntime.beginEditorNavigation,
    toggleAssistant: toggleChat,
    attach: (text) => {
      if (privateTerminal()) return;
      setSelection({ kind: "selection", source: "terminal", text });
      openChat();
    },
  });
  const review = async () => {
    const { nativeAiIntegrations } = await loadChatIntegrations();
    return nativeAiIntegrations.reviewedWrites(
      (id) => workspace()?.spaces.find((space) => space.id === id)?.env,
    );
  };
  const editorViews = editorRegistry({
    spaceFor: (tabId) => {
      const id = editorSpaces().get(tabId);
      return id ? workspace()?.spaces.find((space) => space.id === id) : meta();
    },
    open: openEditor,
    close: (tabId) => void close.request({ kind: "tab", tabId }),
    review:
      props.reviewWrite ??
      (async (id, approved) => (await review()).decide(id, approved)),
    completeInline: props.completeInline,
    nativeCompletion: native
      ? async (request, signal, workspace) => {
          const { nativeAiIntegrations } = await loadChatIntegrations();
          return nativeAiIntegrations.inlineCompletion(workspace)(
            request,
            signal,
          );
        }
      : undefined,
  });
  const switcher = createTabSwitcher(space, (tabId) =>
    act({ kind: "focusTab", tabId }),
  );
  const activeSurface = () =>
    surface.querySelector<HTMLElement>('[data-active-panel="true"]');
  createEffect(
    () => active()?.id,
    (id) => {
      const current = document.activeElement;
      if (
        current instanceof HTMLElement &&
        current.closest(".card-content") &&
        current.closest<HTMLElement>(".card-content")?.dataset.card !==
          String(id)
      )
        current.blur();
    },
  );
  createEffect(
    () =>
      cards
        .layout()
        ?.cards.map((c) => c.activeTabId)
        .join(","),
    (order, previous) => {
      if (
        order !== previous &&
        (order?.includes(",") || previous?.includes(","))
      )
        surface
          ?.querySelector("[data-terminal-area]")
          ?.dispatchEvent(new Event("terax:layout"));
    },
  );
  const panesIn = (ids: number[]) =>
    ids.length &&
    Math.max(
      1,
      ...(space()?.tabs ?? []).map((tab) =>
        tab.kind === "terminal" &&
        tab.tree.kind === "split" &&
        ids.includes(tab.id)
          ? paneLeafIds(tab.tree).length
          : 1,
      ),
    );
  const panesWithout = (moved?: number) =>
    (cards.layout()?.cards ?? []).reduce(
      (total, card) => total + panesIn(card.tabs.filter((id) => id !== moved)),
      0,
    );
  const canSplit = createMemo(() => panesWithout() < 4);
  function swap(direction: "left" | "right" | "up" | "down") {
    const selected = active();
    if (splitLayout() && selected) {
      const bounds = Array.from(
        surface.querySelectorAll<HTMLElement>(".workspace-card:not([hidden])"),
        (el) => {
          const { left, right, top, bottom } = el.getBoundingClientRect();
          return { id: Number(el.dataset.card), left, right, top, bottom };
        },
      );
      return act({
        kind: "swapCard",
        tabId: selected.id,
        direction,
        bounds: cards.zoomed() ? null : bounds,
      });
    }
    const panel = activeSurface();
    pane({
      kind: "swap",
      direction,
      bounds: panel ? capturePaneBounds(panel) : null,
    });
  }
  function zoom(delta: number) {
    const current = prefs?.value?.zoomLevel ?? 1;
    const next =
      delta === 0
        ? 1
        : Math.max(0.5, Math.min(2, Math.round((current + delta) * 100) / 100));
    if (current !== next)
      void commands
        .settingsUpdate({ zoomLevel: next }, null)
        .catch(reportError);
  }
  createEffect(
    () => prefs?.value?.zoomLevel ?? 1,
    (value) => {
      document.documentElement.style.setProperty("--app-zoom", String(value));
      return () => document.documentElement.style.removeProperty("--app-zoom");
    },
  );
  const settings = (section: string | null = null) => {
    void commands.openSettingsWindow(section).catch(reportError);
  };
  let dictate: (() => void) | undefined;
  const closeTab = () => {
    const tab = active();
    if (tab)
      void close.request(
        tab.kind === "terminal" && tab.tree.kind === "split"
          ? { kind: "leaf", leafId: tab.activeLeafId }
          : { kind: "tab", tabId: tab.id },
      );
  };
  if (native)
    onSettled(() => {
      const listening = listen("terax:close-tab", () => {
        if (!close.pending()) closeTab();
      });
      return () => void listening.then((stop) => stop()).catch(console.error);
    });
  const shellHandlers: ShortcutHandlers = {
    "tab.new": () => terminal(),
    "tab.newBlock": () => terminal(true),
    "tab.newPrivate": () => terminal(false, true),
    "tab.newPreview": () => open({ kind: "preview", url: "" }),
    "tab.newEditor": () => setDialog({ kind: "editor" }),
    "tab.close": closeTab,
    "tab.next": () => switcher.step(1),
    "tab.prev": () => switcher.step(-1),
    "tab.selectByIndex": (event) => {
      const id = meta()?.id,
        digit = tabDigit(event, event.shiftKey);
      if (id && digit)
        act({ kind: "focusTabByIndex", spaceId: id, index: digit - 1 });
    },
    "space.overview": () => setOverview(true),
    "space.next": () => act({ kind: "cycleSpace", step: "next" }),
    "space.prev": () => act({ kind: "cycleSpace", step: "previous" }),
    "pane.splitRight": () => split("row"),
    "pane.splitDown": () => split("col"),
    "pane.focusNext": () => cycle(true),
    "pane.focusPrev": () => cycle(false),
    "pane.swapLeft": () => swap("left"),
    "pane.swapRight": () => swap("right"),
    "pane.swapUp": () => swap("up"),
    "pane.swapDown": () => swap("down"),
    "sidebar.toggle": sidebar.toggle,
    "review.toggle": toggleReview,
    "pane.source": () => sidebar.goTo("source-control"),
    "explorer.focus": () => sidebar.goTo("explorer"),
    "voice.toggle": () => dictate?.(),
    "agents.focus": () => native && sidebar.goTo("agents"),
    "explorer.search": () => {
      sidebar.openView("explorer");
      const focus = explorerSearch ?? explorer?.focusSearch;
      if (!focus) pendingSearch = true;
      else
        requestAnimationFrame(() => {
          if (sidebar.view() === "explorer" && !sidebar.collapsed()) focus();
        });
    },
    "explorer.toggleHidden": () => {
      sidebar.openView("explorer");
      void commands
        .settingsUpdate({ showHidden: !prefs?.value?.showHidden }, null)
        .catch(reportError);
    },
    "settings.open": () => settings(),
    "search.focus": () => {
      const editor = paneRuntime.editor();
      if (editor?.openSearch) editor.openSearch();
      else focusSearch?.();
    },
    "view.zoomIn": () => zoom(0.1),
    "view.zoomOut": () => zoom(-0.1),
    "view.zoomReset": () => zoom(0),
    "view.zenMode": () => {
      const next = !zen();
      setZen(next);
      const keys = shortcut("view.zenMode");
      if (next && keys)
        toast.message(
          `Press ${keys.split(" ").join(KEY_SEP)} to leave zen mode`,
          { id: "zen" },
        );
      else toast.dismiss("zen");
    },
    "commandPalette.open": () => setPalette("commands"),
    "commandPalette.files": () => setPalette("files"),
    "commandPalette.content": () => setPalette("content"),
    "ai.toggle": toggleChat,
    // Once a second window of its own. A key someone chose for it still works.
    "ai.toggleMini": toggleChat,
    "ai.askSelection": () => {
      if (privateTerminal()) return;
      const text = activeSelection();
      if (!text?.trim()) return;
      setSelection({
        kind: "selection",
        source: active()?.kind === "terminal" ? "terminal" : "editor",
        text,
      });
      openChat();
    },
    "agent.focusAttention": () => {
      if (forYou) return forYou();
      // In zen mode there is no bell, so go to the first one that waits.
      for (const { group, target } of attention?.value?.lines ?? [])
        if (group === "needs" && target.kind === "pane")
          return void land(target.tabId, target.leafId);
    },
  };
  const runtimeHandlers = createMemo<ShortcutHandlers>(() => {
    const terminal = paneRuntime.terminal();
    const editor = paneRuntime.editor();
    return {
      "terminal.clear": terminal?.clear && (() => terminal.clear?.()),
      "terminal.toggleInput":
        terminal?.toggleInput ?? (blockTab() ? toggleChat : undefined),
      "blocks.prev":
        terminal?.navigateBlocks && (() => terminal.navigateBlocks?.(-1)),
      "blocks.next":
        terminal?.navigateBlocks && (() => terminal.navigateBlocks?.(1)),
      "editor.undo": editor?.undo && (() => editor.undo?.()),
      "editor.redo": editor?.redo && (() => editor.redo?.()),
      "editor.save":
        editor?.save &&
        (() => {
          void runPaneAction(() => editor.save?.());
        }),
      "editor.aiComplete": editor?.aiComplete && (() => editor.aiComplete?.()),
      "editor.codeComplete":
        editor?.codeComplete && (() => editor.codeComplete?.()),
    };
  });
  const handlers = createMemo(() => ({
    ...shellHandlers,
    ...runtimeHandlers(),
  }));
  function activeSelection() {
    return (
      paneRuntime.terminal()?.selection?.() ??
      paneRuntime.editor()?.selection?.()
    );
  }
  const hasSelection = () => !!activeSelection()?.trim();
  const overrides = () => prefs?.value?.shortcuts;
  const welcome = () => {
    const kind = prefs?.value?.welcome;
    return kind !== "seen" && kind;
  };
  const shortcut = (id: keyof ShortcutHandlers) =>
    shortcutLabel(id, overrides());
  installShortcuts({
    handlers,
    user: overrides,
    isDisabled: (id, e) =>
      !!close.pending() ||
      (Object.hasOwn(runtimeHandlers(), id) && !runtimeHandlers()[id]) ||
      shellShortcutDisabled(id, e, {
        activeTab: active(),
        hasSelection,
        cards: splitLayout(),
      }),
  });
  async function openGitHistory(
    path = repository.graphPath() ?? root(),
    cardId?: number,
  ) {
    const spaceId = meta()?.id,
      env = environment();
    if (!spaceId || !path) return;
    const info = await commands.gitResolveRepo(path, env ?? null);
    if (spaceId !== meta()?.id || env !== environment()) return;
    if (!info) throw new Error("No Git repository at this path.");
    const tab = {
      kind: "gitHistory" as const,
      repoRoot: info.repoRoot,
      branch: info.branch,
    };
    if (cardId !== undefined) act({ kind: "openInCard", tabId: cardId, tab });
    else open(tab);
  }
  function openFile(path: string, pin = false) {
    void previews.openFile(path, pin).catch(reportError);
  }
  function openTerminal(path: string) {
    open({ kind: "terminal", cwd: path, blocks: false, private: false });
  }
  async function pinRepository(path: string | null) {
    if (await repository.setTarget(path)) sidebar.openView("source-control");
  }
  async function canReplace(path: string, env: WorkspaceEnv | null) {
    const plans = await Promise.all(
      [false, true].map((dirty) =>
        commands.workspaceClosePlan({
          kind: "deletedPaths",
          env: env ?? { kind: "local" },
          paths: [path],
          dirty,
        }),
      ),
    );
    return plans.every((plan) => plan.closeTabIds.length === 0);
  }
  async function closeDeleted(paths: string[], env: WorkspaceEnv | null) {
    const target = {
      kind: "deletedPaths",
      env: env ?? { kind: "local" },
      paths,
    } as const;
    await close.request({ ...target, dirty: false });
    await close.request({ ...target, dirty: true });
  }
  function DiffView(p: PaneContentData<"git-diff" | "git-commit-file">) {
    return (
      <Show when={p.visible}>
        <Loading>
          <GitDiffPane
            tab={p.tab}
            env={environment() ?? null}
            editorFontSize={prefs?.value?.editorFontSize}
            editorTheme={prefs?.value?.editorTheme ?? "auto"}
          />
        </Loading>
      </Show>
    );
  }
  const views: PaneContentRegistry = {
    explorer: (p) => (
      <AfterFirstShow visible={p.visible && native}>
        <Loading>
          <FileExplorer
            visible={p.visible}
            rootPath={root()}
            spaceId={meta()?.id ?? null}
            workspace={environment()}
            preferences={{
              showHidden: prefs?.value?.showHidden ?? false,
              gitDecorations: prefs?.value?.explorerGitDecorations ?? true,
            }}
            activeFilePath={explorerActiveFile()}
            onOpenFile={openFile}
            onRevealInTerminal={openTerminal}
            onOpenInSourceControl={(path) =>
              void pinRepository(path).catch(reportError)
            }
            onOpenGitHistory={(path) =>
              void openGitHistory(path).catch(reportError)
            }
            onPathRenamed={(from, to, env) =>
              act({
                kind: "retargetPath",
                from,
                to,
                env: env ?? { kind: "local" },
              })
            }
            onPathsDeleted={closeDeleted}
            canReplacePath={canReplace}
            pathDropTarget={p.pathDrop}
            onAttachToAgent={attachFile}
            register={(handle) => {
              explorer = handle;
              if (handle && pendingSearch) {
                pendingSearch = false;
                handle.focusSearch();
              }
            }}
            onError={reportError}
          />
        </Loading>
      </AfterFirstShow>
    ),
    "source-control": (p) => (
      <AfterFirstShow visible={p.visible && native}>
        <Loading>
          <SourceControlPanel
            visible={p.visible}
            topics={repository.topics()}
            workspace={environment() ?? null}
            openError={repository.error()}
            onRetry={repository.retry}
            fixed={repository.fixed()}
            onPinRepository={(path) =>
              void pinRepository(path).catch(reportError)
            }
            onFollowRepositoryContext={() =>
              void pinRepository(null).catch(reportError)
            }
            onNavigateToPath={openTerminal}
            onOpenFile={openFile}
            onOpenDiff={open}
            onOpenHistory={() => openGitHistory().catch(reportError)}
            onReview={native ? changes.open : undefined}
            generateCommitMessage={async (repoRoot, workspace) => {
              const { nativeAiIntegrations } = await loadChatIntegrations();
              return nativeAiIntegrations.generateCommitMessage(
                repoRoot,
                workspace ?? undefined,
              );
            }}
          />
        </Loading>
      </AfterFirstShow>
    ),
    agents: (p) => (
      <Show when={p.visible && native}>
        <Loading>
          <AgentsView
            tabs={space()?.tabs}
            activeTabId={space()?.activeTabId}
            onLaunch={(cwd) => setDialog({ kind: "agents", cwd })}
            onOpenFolder={
              environment()?.kind === "local" ? openTerminal : undefined
            }
            onActivate={activateAgent}
            onLand={land}
            onOpenTab={(tabId) => act({ kind: "focusTab", tabId })}
            onAnswer={(session) => {
              if (!forYou) setZen(false);
              requestAnimationFrame(() => forYou?.(session));
            }}
            renderIcon={(agent) => <AgentMark agent={agent} size={14} />}
          />
        </Loading>
      </Show>
    ),
    "git-history": (p) => (
      <Show when={p.visible}>
        <Loading>
          <GitHistoryPane
            repoRoot={p.tab.repoRoot}
            workspace={environment() ?? null}
            active={p.visible}
            onOpenFile={open}
            registerCapabilities={p.registerCapabilities}
            onFocusSearch={() => focusSearch?.()}
          />
        </Loading>
      </Show>
    ),
  };
  const registry: PaneContentRegistry = {
    ...views,
    ...previews.registry,
    ...editorViews,
    "git-diff": DiffView,
    "git-commit-file": DiffView,
    get terminal() {
      return prefs?.value && environment()
        ? terminalFeature?.Terminal
        : undefined;
    },
    chat: (pane) => (
      <Loading>
        <ChatSurface
          visible={pane.visible}
          connect={providers.ready() && !providers.configured()}
          settings={prefs?.value}
          cwd={privateTerminal() ? null : cwd()}
          workspaceRoot={meta()?.root}
          activeFile={filePath(active())}
          terminalPrivate={privateTerminal()}
          workspace={environment()}
          selection={selection()}
          onSelectionConsumed={() => setSelection(undefined)}
          onRunInTerminal={
            !privateTerminal()
              ? paneRuntime.terminal()?.insertCommand
              : undefined
          }
          providerAvailable={providers.available}
          asked={asked()}
          onApprovalPending={showChat}
          onAgentStatus={setChatStatus}
          attachmentPath={pane.attachment}
          onAttachmentConsumed={pane.consumeAttachment}
          onReviewEdit={async (sessionId, edit) => {
            const id = meta()?.id;
            if (!id) throw new Error("The review workspace is unavailable");
            await (await review()).open(id, sessionId, edit);
            setChatOpen(false);
          }}
          onClose={closeChat}
          onOpenSettings={(section = "models") => settings(section)}
        />
      </Loading>
    ),
    ...props.registry,
  };
  const shell = () => (
    <div class="relative flex h-screen flex-col overflow-hidden bg-frame text-foreground">
      <Show
        when={!zen()}
        fallback={
          // Room for the macOS window buttons, and a place to drag the window by.
          <div data-tauri-drag-region="" class="h-7 shrink-0" />
        }
      >
        <Header
          onToggleSidebar={sidebar.toggle}
          onOpenCommandPalette={() => setPalette("commands")}
          onOpenSettings={() => settings()}
          bell={{
            count: attention?.value?.needsCount ?? 0,
            shortcut: shortcut("agent.focusAttention").split(" ").join(KEY_SEP),
            tabs: space()?.tabs,
            activeTabId: space()?.activeTabId,
            onLand: land,
            onOpenTab: (tabId) => act({ kind: "focusTab", tabId }),
            onOpenFolder:
              environment()?.kind === "local" ? openTerminal : undefined,
            register: (jump) => {
              forYou = jump;
            },
          }}
          searchTarget={paneRuntime.search()}
          searchShortcut={shortcut("search.focus").split(" ").join(KEY_SEP)}
          registerSearchFocus={(fn) => {
            focusSearch = fn;
          }}
          spaceSwitcher={
            <SpaceSwitcher
              open={overview()}
              onOpenChange={setOverview}
              spaces={workspace()?.spaces ?? []}
              activeId={meta()?.id ?? null}
              activeView={space()}
              root={root()}
              agents={entities?.value}
              shortcut={shortcut("space.overview")}
              onClose={close.request}
            />
          }
          renderTabs={(compact) => bar(true, compact)}
        />
      </Show>
      <main class="zoom-content flex min-h-0 flex-1 flex-col">
        <Sidebar
          controller={sidebar}
          changedCount={repo()?.changedCount}
          renderView={(view) => (
            <div tabindex={-1} class="h-full min-h-0 terax-panel-in">
              <PaneContent
                content={
                  view === "explorer"
                    ? {
                        kind: view,
                        visible: !sidebar.collapsed(),
                        pathDrop: terminalFeature?.pathDrop,
                        registerSearch: registerExplorerSearch,
                      }
                    : { kind: view, visible: !sidebar.collapsed() }
                }
                registry={registry}
              />
            </div>
          )}
        >
          <div class="relative flex h-full min-h-0 pl-0.5 pr-2">
            <div class="workspace-surface flex h-full min-h-0 min-w-0 flex-1 flex-col">
              <div
                ref={surface}
                data-terminal-stack=""
                data-zen={zen() ? "" : undefined}
                data-multiple={
                  splitLayout() && !cards.zoomed() ? "" : undefined
                }
                class="relative min-h-0 flex-1"
              >
                <div
                  data-terminal-area=""
                  aria-hidden="true"
                  class={[
                    "zoom-exempt pointer-events-none absolute inset-0 overflow-hidden",
                    !space()?.tabs.some(
                      (t) => t.kind === "terminal" && cards.shown(t.id),
                    ) && "opacity-0",
                  ]}
                />
                <CardHeaders
                  model={cards}
                  active={active()?.id ?? 0}
                  focus={focusCard}
                  split={canSplit() ? splitCard : undefined}
                  render={(card) => bar(false, undefined, card)}
                />
                <For each={panels()} keyed={(tab) => tab.id}>
                  {(tab) => {
                    const shown = () => cards.shown(tab().id);
                    // Keep the last rect for a hidden card so an embedded
                    // preview keeps its layout instead of collapsing to zero.
                    let lastRect: ReturnType<typeof cardStyle>;
                    const style = () => {
                      const rect = cardStyle(cards.rect(tab().id));
                      if (rect) lastRect = rect;
                      return shown()
                        ? rect
                        : {
                            ...lastRect,
                            visibility: "hidden" as const,
                            pointerEvents: "none" as const,
                          };
                    };
                    return (
                      <Show when={!tab().cold || shown()}>
                        <div
                          data-active-panel={String(tab().id === active()?.id)}
                          data-card={tab().id}
                          class="card-content"
                          aria-hidden={!shown() ? "true" : undefined}
                          inert={!shown()}
                          style={style()}
                          onPointerDown={() => focusCard(tab().id)}
                          onFocusIn={() => focusCard(tab().id)}
                        >
                          <div
                            class={[
                              "card-body",
                              tab().kind === "terminal" && "card-terminal",
                            ]}
                          >
                            <PaneTree
                              tab={tab()}
                              visible={shown()}
                              focused={active()?.id === tab().id}
                              registry={registry}
                              runtime={paneRuntime}
                              onError={reportError}
                              onVisibleLeavesChanged={visibleLeaves}
                            />
                          </div>
                        </div>
                      </Show>
                    );
                  }}
                </For>
              </div>
              <WorkspaceInputBar
                native={native}
                block={blockTab()}
                terminal={active()?.kind === "terminal"}
                cwd={cwd()}
                home={home()}
                branch={here()?.branch}
                prompt={terminalFeature?.Prompt}
                leafId={activeTerminal()?.activeLeafId}
                ptyId={paneRuntime.terminal()?.ptyId}
                shortcut={shortcut("terminal.toggleInput")}
                focused={!chatOpen()}
              />
            </div>
            <Show when={reviewTarget()}>
              {(target) => (
                <Loading>
                  <ReviewCard
                    target={target()}
                    env={environment() ?? null}
                    pane={changes.agent()}
                    shortcut={shortcut("review.toggle")}
                    onLeave={focusPane}
                    onClose={closeReview}
                    onOpenFile={(path, line) => openEditor(path, line)}
                    onLayout={() =>
                      surface
                        .querySelector("[data-terminal-area]")
                        ?.dispatchEvent(new Event("terax:layout"))
                    }
                    onError={reportError}
                  />
                </Loading>
              )}
            </Show>
          </div>
        </Sidebar>
      </main>
      <Show when={!zen()}>
        <StatusBar
          tabMenu={<Show when={!active()}>{bar(false)}</Show>}
          cwd={cwd()}
          filePath={filePath(active())}
          review={
            here() || reviewTarget()
              ? {
                  open: !!reviewTarget(),
                  added: here()?.added,
                  removed: here()?.removed,
                  shortcut: shortcut("review.toggle"),
                  onToggle: toggleReview,
                }
              : undefined
          }
          diagnostics={paneRuntime.editor()?.diagnostics?.()}
          voice={
            <Loading>
              <Voice
                ref={(toggle: () => void) => {
                  dictate = toggle;
                }}
                shortcut={shortcut("voice.toggle")}
                terminal={() => paneRuntime.terminal()}
              />
            </Loading>
          }
          lspStatus={
            <Show when={active()?.kind === "editor"}>
              <Loading>
                <LspStatusPill filePath={filePath(active())} />
              </Loading>
            </Show>
          }
          home={home()}
          environment={meta()?.env}
          onWorkspaceChange={(env) => {
            const id = meta()?.id;
            if (id)
              void commands
                .workspaceSwitchEnvironment(id, env)
                .then((ids) => {
                  terminalFeature?.dispose(ids);
                  return env.kind === "wsl"
                    ? commands.settingsUpdate(
                        { lastWslDistro: env.distro },
                        null,
                      )
                    : null;
                })
                .catch(reportError);
          }}
          onCd={(path) => {
            const terminal = paneRuntime.terminal();
            if (terminal?.cd) void runPaneAction(() => terminal.cd?.(path));
          }}
          privateActive={
            active()?.kind === "terminal" &&
            (active() as Extract<Tab_Serialize, { kind: "terminal" }>).private
          }
          showHidden={prefs?.value?.showHidden}
          usage={
            <Show when={active()?.kind === "terminal" && entities?.value}>
              <Loading>
                <UsageChip
                  tabs={space()?.tabs}
                  activeTabId={space()?.activeTabId}
                />
              </Loading>
            </Show>
          }
          onAsk={toggleChat}
          asking={chatOpen()}
          askStatus={chatStatus()}
          askShortcut={shortcut("ai.toggle")}
        />
      </Show>
      <Show when={chatLoaded()}>
        <PaneContent
          content={{
            kind: "chat",
            get attachment() {
              return attachment();
            },
            consumeAttachment: () => setAttachment(undefined),
            get visible() {
              return chatOpen();
            },
          }}
          registry={registry}
        />
      </Show>
      <Show
        when={/available|downloading|waiting|ready/.test(
          updater?.value?.status.kind ?? "",
        )}
      >
        <Loading>
          <UpdaterNotice />
        </Loading>
      </Show>
      <Show when={notices?.value?.length ? notices.value : undefined}>
        {(items) => (
          <Loading>
            <Notices items={items()} />
          </Loading>
        )}
      </Show>
      <Show when={!__TERAX_BENCH__ && welcome()} keyed>
        {(kind) => (
          <Loading>
            <Welcome
              kind={kind}
              activeTabId={space() && (active()?.id ?? null)}
              palette={!!palette()}
              onClosed={() => requestAnimationFrame(focusPane)}
            />
          </Loading>
        )}
      </Show>
      <TabSwitcherHud
        view={space()}
        agents={entities?.value}
        controller={switcher}
      />
      <Show when={palette()}>
        {(mode) => (
          <Loading>
            <WorkspacePalette
              initialMode={mode()}
              handlers={handlers()}
              shortcut={shortcut}
              openShortcuts={() => settings("shortcuts")}
              openGit={() => void openGitHistory().catch(reportError)}
              newSpace={() => {
                const env = environment();
                if (env)
                  act({
                    kind: "createSpace",
                    name: `Space ${(workspace()?.spaces.length ?? 0) + 1}`,
                    root: root(),
                    env,
                  });
              }}
              switchSpace={(spaceId) => act({ kind: "switchSpace", spaceId })}
              agents={entities?.value}
              onActivateSession={(tabId, leafId) => void land(tabId, leafId)}
              switchTab={(tabId) => act({ kind: "focusTab", tabId })}
              spaces={workspace()?.spaces ?? []}
              activeSpaceId={meta()?.id}
              tabs={space()?.tabs ?? []}
              activeTab={active()}
              searchable={!!paneRuntime.search()}
              canSplit={canSplit()}
              root={root()}
              folder={cwd()}
              env={environment() ?? { kind: "local" }}
              showHidden={!!prefs?.value?.showHidden}
              onOpenFile={(path, line, column) =>
                void openPaletteFile(path, line, column).catch(reportError)
              }
              saveAs={
                paneRuntime.editor()?.saveAs
                  ? () =>
                      void runPaneAction(() => paneRuntime.editor()?.saveAs?.())
                  : undefined
              }
              launchAgents={() => launchAgents()}
              setUpAgents={() =>
                void commands
                  .settingsUpdate({ welcome: "agents" }, null)
                  .catch(reportError)
              }
              insertCommand={paneRuntime.terminal()?.insertCommand}
              onDismiss={() => setPalette(null)}
            />
          </Loading>
        )}
      </Show>
      <Show when={editorDialog() && meta()}>
        {(s) => (
          <NewFileDialog
            cardId={editorDialog()?.cardId}
            root={
              editorDialog()?.cwd === undefined
                ? root()
                : (editorDialog()?.cwd ?? null)
            }
            spaceId={s().id}
            env={s().env}
            dismiss={() => setDialog(null)}
          />
        )}
      </Show>
      <Show when={agentLaunchDialog()} keyed>
        {(launch) => {
          const closeLauncher = () => setDialog(null);
          const content = () => (
            <Show when={meta()}>
              {(s) => (
                <Loading
                  fallback={
                    <p class="text-sm text-muted-foreground">Loading agents…</p>
                  }
                >
                  <AgentLauncher
                    spaceId={s().id}
                    cardId={launch.cardId}
                    cwd={launch.cwd === undefined ? root() : launch.cwd}
                    instances={
                      launch.cwd && launch.cardId === undefined ? 1 : undefined
                    }
                    commands={prefs?.value?.agentLaunchCommands}
                    onBack={
                      launch.back &&
                      (() => {
                        closeLauncher();
                        launch.back?.();
                      })
                    }
                    onLaunched={(tabId, request, ownerId) => {
                      terminalFeature?.launch(tabId, ownerId, request);
                      closeLauncher();
                    }}
                  />
                </Loading>
              )}
            </Show>
          );
          return launch.anchor ? (
            <Loading>
              <AgentLauncherPopover
                anchor={launch.anchor}
                label="Launch agents"
                offset={6}
                class="w-[340px] max-w-[calc(100vw-16px)] gap-0 overflow-hidden rounded-2xl p-1.5"
                onClose={closeLauncher}
              >
                {content()}
              </AgentLauncherPopover>
            </Loading>
          ) : (
            <Dialog
              title={
                launch.cwd
                  ? `New session in ${launch.cwd.split(/[\\/]/).filter(Boolean).at(-1)}`
                  : "Launch agents"
              }
              onDismiss={closeLauncher}
            >
              {content()}
            </Dialog>
          );
        }}
      </Show>
      {__TERAX_BENCH__ && BenchBridge && (
        <Loading>
          <BenchBridge
            space={space}
            spaceId={() => meta()?.id}
            renderer={() => prefs?.value?.terminalRenderer ?? "auto"}
          />
        </Loading>
      )}
      <Show when={close.pending()}>
        {(plan) => (
          <Loading>
            <CloseDialog
              plan={plan()}
              tabs={panels()}
              onCancel={close.cancel}
              onConfirm={close.confirm}
              onQuitWhenDone={close.quitWhenDone}
            />
          </Loading>
        )}
      </Show>
    </div>
  );
  return (
    <LspProvider
      native={native}
      settings={prefs?.value}
      environment={environment()}
    >
      {shell()}
    </LspProvider>
  );
}
