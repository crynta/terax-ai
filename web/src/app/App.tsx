import { CloseDialog } from "@/app/CloseDialog";
import { reportError } from "@/app/close";
import { NewFileDialog } from "@/app/NewFileDialog";
import { providerAvailability } from "@/app/providerAvailability";
import { repositorySummary } from "@/app/repositorySummary";
import {
  AfterFirstShow,
  FileExplorer,
  GitDiffPane,
  GitHistoryPane,
  SourceControlPanel,
} from "@/app/repositoryViews";
import { createTabSwitcher, TabSwitcherHud } from "@/app/TabSwitcher";
import { installThemeEditing } from "@/app/theme-editing/themeEditBridge";
import { createWindowLifecycle } from "@/app/windowLifecycle";
import {
  type AgentEntity_Serialize,
  type AgentsSummary_Serialize,
  type Attachment,
  commands,
  type OpenTab_Deserialize,
  type PaneAction_Deserialize,
  type Settings_Serialize,
  type Tab_Serialize,
  type WorkspaceCommand_Deserialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { KEY_SEP } from "@/core/platform";
import { useStateStreamToken, useTopic } from "@/core/state";
import { workspaceTopics } from "@/core/workspace";
import { createAgentDecisionReadiness } from "@/features/agents";
import { loadBenchBridge } from "@/features/bench";
import { loadChatIntegrations, loadChatSurface } from "@/features/chat";
import { installControlBridge } from "@/features/control";
import type { InlineCompletionProvider } from "@/features/editor";
import { editorRegistry } from "@/features/editor";
import type { FileExplorerHandle } from "@/features/explorer";
import { Header } from "@/features/header";
import {
  activeTerminalCwd,
  type InputMode,
  WorkspaceInputBar,
} from "@/features/input-bar";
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
} from "@/features/panes";
import { previewRegistry } from "@/features/preview";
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
import { loadAgentLauncher, TabBar } from "@/features/tabs";
import type { createTerminalFeature } from "@/features/terminal";
import {
  loadTerminalDiagnostics,
  terminalDiagnosticsEnabled,
} from "@/features/terminal";
import { UpdaterNotice } from "@/features/updater";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { Icon } from "@/ui/Icon";
import {
  AlertCircleIcon,
  Loading03Icon,
  Message01Icon,
} from "@hugeicons/core-free-icons";
import { isTauri } from "@tauri-apps/api/core";
import { homeDir } from "@tauri-apps/api/path";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  Loading,
  lazy,
  Show,
} from "solid-js";

const LspStatusPill = lazy(loadLspStatusPill, {
  export: "LspStatusPill",
});

const AgentLauncher = lazy(loadAgentLauncher, { export: "AgentLauncher" });
const AgentLauncherPopover = lazy(() => import("@/ui/AnchoredPopover"));
const ChatSurface = lazy(loadChatSurface);
const WorkspacePalette = lazy(loadWorkspacePalette);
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
  const summary = native
    ? (useTopic("agents:summary") as { value?: AgentsSummary_Serialize })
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
    () => !!streamToken?.() && !!entities?.value && !!summary?.value && !zen(),
  );
  const [overview, setOverview] = createSignal(false);
  const [palette, setPalette] = createSignal<
    "commands" | "files" | "content" | null
  >(null);
  const [dialog, setDialog] = createSignal<
    | { kind: "editor" }
    | { kind: "agents"; back?: () => void; anchor?: HTMLButtonElement }
    | null
  >(null);
  const agentLaunchDialog = () => {
    const current = dialog();
    return current?.kind === "agents" ? current : null;
  };
  function launchAgents(back?: () => void, anchor?: HTMLButtonElement) {
    setDialog({ kind: "agents", back, anchor });
  }
  const [assistantVisible, setAssistantVisible] = createSignal(false);
  const [mini, setMini] = createSignal(false);
  const [selection, setSelection] =
    createSignal<Extract<Attachment, { kind: "selection" }>>();
  const providers = providerAvailability(
    native,
    () => prefs?.value,
    reportError,
  );
  const [agentStatus, setAgentStatus] = createSignal<{
    label: string;
    error?: boolean;
  }>();
  const controlsHost = document.createElement("div");
  controlsHost.className = "flex items-center gap-1";
  const [awaitingProvider, setAwaitingProvider] = createSignal(false);
  createEffect(
    () =>
      awaitingProvider() && providers.ready()
        ? {
            configured: providers.configured(),
            open: assistantVisible() || mini(),
          }
        : undefined,
    (status) => {
      if (!status) return;
      setAwaitingProvider(false);
      if (!status.configured) {
        setSelection(undefined);
        setAttachment(undefined);
        if (!status.open) return;
        setAssistantVisible(true);
        setMini(false);
        settings("models");
      }
    },
  );
  function canOpenAssistant() {
    if (providers.configured()) return true;
    if (!providers.ready()) {
      setAwaitingProvider(true);
      return true;
    }
    setAssistantVisible(true);
    settings("models");
    return false;
  }
  const openAssistant = () => {
    if (canOpenAssistant()) setAssistantVisible(true);
  };
  const openConversation = () => setMini(true);
  const toggleMini = () => {
    if (mini()) setMini(false);
    else if (canOpenAssistant()) openConversation();
  };
  function privateTerminal() {
    const tab = active();
    return tab?.kind === "terminal" && tab.private;
  }

  const toggleAssistant = () => {
    if (assistantVisible() && (!blockTab() || providers.configured()))
      setInputMode("shell");
    else openAssistant();
  };
  const setInputMode = (mode: InputMode) => {
    if (mode === "ai") return openAssistant();
    setAssistantVisible(false);
    if (blockTab()) return;
    // Return to the editing surface without activating a search field.
    const pane = paneRuntime.terminal() ?? paneRuntime.editor();
    pane?.search?.focus();
  };
  const [visible, setVisible] = createSignal<{
    tab: number;
    leaves: readonly number[];
  }>();
  const [attachment, setAttachment] = createSignal<string>();
  function attachFile(path: string) {
    if (privateTerminal() || !canOpenAssistant()) return;
    setAttachment(path);
    setAssistantVisible(true);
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
  let pendingFocus = false;
  let surface!: HTMLDivElement;
  let focusSearch: (() => void) | undefined;
  const sidebar = createSidebar(() => ({
    isFocused: () => explorer?.isFocused() ?? false,
    focus: () => {
      if (explorer) explorer.focus();
      else pendingFocus = true;
    },
  }));
  const lastTerminal = createMemo(() => {
    const view = space();
    if (!view) return null;
    for (const id of view.tabMru) {
      const tab = view.tabs.find((tab) => tab.id === id);
      if (tab?.kind === "terminal" && tab.cwd) return tab.cwd;
    }
    return null;
  });
  const root = createMemo(
    () => cwd() ?? lastTerminal() ?? meta()?.root ?? home(),
  );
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
    sidebar: sidebar.view,
    collapsed: sidebar.collapsed,
    decorations: () => prefs?.value?.explorerGitDecorations ?? true,
    showBranch: () => !!cwd() && (blockTab() || assistantVisible()),
  });
  const repo = repository.summary;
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
  function open(tab: OpenTab_Deserialize) {
    const id = meta()?.id;
    if (id) act({ kind: "openTab", spaceId: id, tab, activate: true });
  }
  function terminal(blocks = false, privateTab = false) {
    open({ kind: "terminal", cwd: root(), blocks, private: privateTab });
  }
  function activateAgent(tabId: number, leafId: number) {
    void commands
      .workspaceCommand({ kind: "focusTab", tabId })
      .then(() => commands.workspacePane(tabId, { kind: "focus", leafId }))
      .catch(reportError);
  }
  const { close } = createWindowLifecycle({
    disposeLeaves: (ids) => terminalFeature?.dispose(ids),
    activeTab: active,
    root,
    agents: () => entities?.value,
    assistantVisible: () => assistantVisible() || mini(),
    visiblePaneIds: () =>
      visible()?.tab === active()?.id ? visible()?.leaves : undefined,
    activateAgent: (notification) => {
      if (notification.source === "local") openConversation();
      else if (notification.tabId != null)
        activateAgent(notification.tabId, notification.leafId);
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
    root: () => {
      const terminal = space()?.tabs.find(
        (tab) => tab.kind === "terminal" && tab.cwd,
      );
      return cwd() ?? (terminal?.kind === "terminal" ? terminal.cwd : null);
    },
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
    toggleAssistant,
    attach: (text) => {
      if (privateTerminal() || !canOpenAssistant()) return;
      setSelection({ kind: "selection", source: "terminal", text });
      setAssistantVisible(true);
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
  function swap(direction: "left" | "right" | "up" | "down") {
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
  const shellHandlers: ShortcutHandlers = {
    "tab.new": () => terminal(),
    "tab.newBlock": () => terminal(true),
    "tab.newPrivate": () => terminal(false, true),
    "tab.newPreview": () => open({ kind: "preview", url: "" }),
    "tab.newEditor": () => setDialog({ kind: "editor" }),
    "tab.close": () => {
      const tab = active();
      if (tab)
        void close.request(
          tab.kind === "terminal" && tab.tree.kind === "split"
            ? { kind: "leaf", leafId: tab.activeLeafId }
            : { kind: "tab", tabId: tab.id },
        );
    },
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
    "pane.splitRight": () => pane({ kind: "split", direction: "row" }),
    "pane.splitDown": () => pane({ kind: "split", direction: "col" }),
    "pane.focusNext": () => pane({ kind: "cycle", forward: true }),
    "pane.focusPrev": () => pane({ kind: "cycle", forward: false }),
    "pane.swapLeft": () => swap("left"),
    "pane.swapRight": () => swap("right"),
    "pane.swapUp": () => swap("up"),
    "pane.swapDown": () => swap("down"),
    "sidebar.toggle": sidebar.toggle,
    "pane.source": () => sidebar.cycleView("source-control"),
    "explorer.focus": sidebar.toggleExplorerFocus,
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
    "view.zenMode": () => setZen((v) => !v),
    "commandPalette.open": () => setPalette("commands"),
    "commandPalette.files": () => setPalette("files"),
    "commandPalette.content": () => setPalette("content"),
    "ai.toggle": toggleAssistant,
    "ai.toggleMini": toggleMini,
    "ai.askSelection": () => {
      if (privateTerminal() || !canOpenAssistant()) return;
      const text = activeSelection();
      if (!text?.trim()) return;
      setSelection({
        kind: "selection",
        source: active()?.kind === "terminal" ? "terminal" : "editor",
        text,
      });
      setAssistantVisible(true);
    },
    "agent.focusAttention": () => {
      const id = summary?.value?.nextWaiting;
      const agent = id != null ? entities?.value?.[id] : undefined;
      if (agent?.tabId != null && agent.leafId != null)
        activateAgent(agent.tabId, agent.leafId);
    },
  };
  const runtimeHandlers = createMemo<ShortcutHandlers>(() => {
    const terminal = paneRuntime.terminal();
    const editor = paneRuntime.editor();
    return {
      "terminal.clear": terminal?.clear && (() => terminal.clear?.()),
      "terminal.toggleInput":
        terminal?.toggleInput ?? (blockTab() ? toggleAssistant : undefined),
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
  const shortcut = (id: keyof ShortcutHandlers) =>
    shortcutLabel(id, overrides());
  installShortcuts({
    handlers,
    user: overrides,
    isDisabled: (id, e) =>
      !!close.pending() ||
      (Object.hasOwn(runtimeHandlers(), id) && !runtimeHandlers()[id]) ||
      shellShortcutDisabled(id, e, { activeTab: active(), hasSelection }),
  });
  async function openGitHistory(path = repository.graphPath() ?? root()) {
    const spaceId = meta()?.id,
      env = environment();
    if (!spaceId || !path) return;
    const info = await commands.gitResolveRepo(path, env ?? null);
    if (spaceId !== meta()?.id || env !== environment()) return;
    if (!info) throw new Error("No Git repository at this path.");
    open({ kind: "gitHistory", repoRoot: info.repoRoot, branch: info.branch });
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
              if (handle && pendingFocus) {
                pendingFocus = false;
                handle.focus();
              }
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
          mini={mini()}
          expand={openAssistant}
          onOpenConversation={() => setMini(true)}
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
          controlsHost={assistantVisible() && !zen() ? controlsHost : undefined}
          providerAvailable={providers.available}
          onApprovalPending={openConversation}
          onAgentStatus={setAgentStatus}
          attachmentPath={pane.attachment}
          onAttachmentConsumed={pane.consumeAttachment}
          onReviewEdit={async (sessionId, edit) => {
            const id = meta()?.id;
            if (!id) throw new Error("The review workspace is unavailable");
            await (await review()).open(id, sessionId, edit);
            setMini(false);
          }}
          onClose={() => setMini(false)}
          onOpenSettings={(section = "models") => settings(section)}
        />
      </Loading>
    ),
    ...props.registry,
  };
  const shell = () => (
    <div class="relative flex h-screen flex-col overflow-hidden bg-frame text-foreground">
      <Show when={!zen()}>
        <Header
          onToggleSidebar={sidebar.toggle}
          onOpenCommandPalette={() => setPalette("commands")}
          onOpenSettings={() => settings()}
          onActivateAgent={activateAgent}
          onActivateLocalAgent={openConversation}
          agents={summary?.value}
          agentEntities={Object.values(entities?.value ?? {})}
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
          renderTabs={(compact) => (
            <TabBar
              tabs={space()?.tabs ?? []}
              activeId={space()?.activeTabId ?? null}
              spaceId={meta()?.id ?? null}
              spaces={workspace()?.spaces ?? []}
              agents={entities?.value}
              compact={compact()}
              onClose={close.request}
              terminalCwd={root()}
              shortcut={(id) => shortcut(id).split(" ").join(KEY_SEP)}
              onNewEditor={() => setDialog({ kind: "editor" })}
              onLaunchAgents={launchAgents}
              onOpenNewTabMenu={() => {
                if (agentLaunchDialog()?.anchor) setDialog(null);
              }}
              onNewGitGraph={() => void openGitHistory().catch(reportError)}
            />
          )}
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
          <div class="h-full min-h-0 pl-0.5 pr-2">
            <div class="terax-pane flex h-full min-h-0 flex-col">
              <div
                ref={surface}
                data-terminal-stack=""
                class="relative min-h-0 flex-1"
              >
                <div
                  data-terminal-area=""
                  aria-hidden="true"
                  class={[
                    "zoom-exempt pointer-events-none absolute inset-0 overflow-hidden",
                    !activeTerminal() && "opacity-0",
                  ]}
                />
                <For each={panels()} keyed={(tab) => tab.id}>
                  {(tab) => {
                    const active = () => tab().id === space()?.activeTabId;
                    return (
                      <Show when={!tab().cold || active()}>
                        <div
                          data-active-panel={String(active())}
                          aria-hidden={!active() ? "true" : undefined}
                          inert={!active()}
                          class={[
                            "absolute inset-0",
                            tab().kind === "terminal" && "px-3 pt-2 pb-2",
                            !active() && "pointer-events-none opacity-0",
                          ]}
                        >
                          <PaneTree
                            tab={tab()}
                            visible={active()}
                            registry={registry}
                            runtime={paneRuntime}
                            onError={reportError}
                            onVisibleLeavesChanged={(id, leaves) => {
                              if (id === space()?.activeTabId)
                                setVisible({ tab: id, leaves });
                            }}
                          />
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
                branch={repo()?.branch}
                prompt={terminalFeature?.Prompt}
                leafId={activeTerminal()?.activeLeafId}
                ptyId={paneRuntime.terminal()?.ptyId}
                shortcut={shortcut("terminal.toggleInput")}
                attachment={attachment()}
                consumeAttachment={() => setAttachment(undefined)}
                conversationVisible={mini()}
                assistantVisible={assistantVisible()}
                providerConfigured={providers.configured()}
                providersLoading={!providers.ready()}
                onConnect={() => settings("models")}
                onMode={setInputMode}
                registry={registry}
              />
            </div>
          </div>
        </Sidebar>
      </main>
      <Show when={!zen()}>
        <StatusBar
          cwd={cwd()}
          filePath={filePath(active())}
          diagnostics={paneRuntime.editor()?.diagnostics?.()}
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
          agentControls={
            <Show when={agentStatus()}>
              {(status) => (
                <button
                  type="button"
                  title="Open AI log"
                  onClick={openConversation}
                  class={[
                    "flex h-6 items-center gap-1.5 rounded-md border px-1.5 text-[11px]",
                    status().error
                      ? "border-destructive/40 text-destructive"
                      : "border-border/60 text-muted-foreground",
                  ]}
                >
                  <Icon
                    icon={status().error ? AlertCircleIcon : Loading03Icon}
                    size={12}
                    class={status().error ? "" : "animate-spin"}
                  />
                  <span class="max-w-[180px] truncate">{status().label}</span>
                </button>
              )}
            </Show>
          }
          composerControls={
            assistantVisible() && providers.configured() ? (
              <div class="flex items-center gap-1">
                {controlsHost}
                <Button
                  size="xs"
                  variant="ghost"
                  title="Close AI panel"
                  aria-label="Close AI panel"
                  onClick={() => setAssistantVisible(false)}
                >
                  {shortcut("ai.toggle")}
                </Button>
                <Button
                  size="icon-xs"
                  variant="ghost"
                  title={
                    mini() ? "Close AI chat window" : "Open AI chat window"
                  }
                  aria-label={
                    mini() ? "Close AI chat window" : "Open AI chat window"
                  }
                  onClick={toggleMini}
                >
                  <Icon icon={Message01Icon} size={13} />
                </Button>
              </div>
            ) : undefined
          }
          onOpenAi={openAssistant}
          aiShortcut={shortcut("ai.toggle")}
        />
      </Show>
      {native && <UpdaterNotice />}
      <TabSwitcherHud view={space()} controller={switcher} />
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
              switchTab={(tabId) => act({ kind: "focusTab", tabId })}
              spaces={workspace()?.spaces ?? []}
              activeSpaceId={meta()?.id}
              tabs={space()?.tabs ?? []}
              activeTab={active()}
              searchable={!!paneRuntime.search()}
              root={root()}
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
              insertCommand={paneRuntime.terminal()?.insertCommand}
              onDismiss={() => setPalette(null)}
            />
          </Loading>
        )}
      </Show>
      <Show when={dialog()?.kind === "editor" && meta()}>
        {(s) => (
          <NewFileDialog
            root={root()}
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
                    cwd={root()}
                    commands={prefs?.value?.agentLaunchCommands}
                    onBack={() => {
                      closeLauncher();
                      launch.back?.();
                    }}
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
            <Dialog title="Launch agents" onDismiss={closeLauncher}>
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
      <CloseDialog
        plan={close.pending()}
        tabs={panels()}
        onCancel={close.cancel}
        onConfirm={close.confirm}
      />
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
