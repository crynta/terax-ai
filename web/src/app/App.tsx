import { CloseDialog } from "@/app/CloseDialog";
import { reportError } from "@/app/close";
import { NewFileDialog } from "@/app/NewFileDialog";
import { repositorySummary } from "@/app/repositorySummary";
import { ShellDialog } from "@/app/ShellDialog";
import { createTabSwitcher, TabSwitcherHud } from "@/app/TabSwitcher";
import { createWindowLifecycle } from "@/app/windowLifecycle";
import {
  type AgentEntity_Serialize,
  type AgentsSummary_Serialize,
  commands,
  type OpenTab_Deserialize,
  type PaneAction_Deserialize,
  type Settings_Serialize,
  type Tab_Serialize,
  type WorkspaceCommand_Deserialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { workspaceTopics } from "@/core/workspace";
import { LspProvider } from "@/features/lsp/editorLsp";
import type { InlineCompletionProvider } from "@/features/editor/inlineCompletion";
import { editorRegistry } from "@/features/editor/registry";
import { Header } from "@/features/header/Header";
import {
  activeTerminalCwd,
  type InputMode,
  WorkspaceInputBar,
} from "@/features/input-bar/WorkspaceInputBar";
import { ShellPalette } from "@/features/palette/ShellPalette";
import {
  PaneContent,
  type PaneContentRegistry,
} from "@/features/panes/PaneContent";
import { capturePaneBounds, PaneTree } from "@/features/panes/PaneTree";
import { previewRegistry } from "@/features/preview/registry";
import { createPaneRuntime } from "@/features/panes/paneRuntime";
import {
  installShortcuts,
  SHORTCUTS,
  type ShortcutHandlers,
  shellShortcutDisabled,
  shortcutLabel,
  tabDigit,
} from "@/features/shortcuts/shortcuts";
import { createSidebar, Sidebar } from "@/features/sidebar/Sidebar";
import { SpaceSwitcher } from "@/features/spaces/SpaceSwitcher";
import { StatusBar } from "@/features/statusbar/StatusBar";
import { AgentLauncher } from "@/features/tabs/AgentLauncher";
import { TabBar } from "@/features/tabs/TabBar";
import { tabLabel } from "@/features/tabs/tabPresentation";
import { UpdaterNotice } from "@/features/updater/UpdaterNotice";
import { Button } from "@/ui/button";
import { KEY_SEP } from "@shared/lib/platform";
import { isTauri } from "@tauri-apps/api/core";
import { homeDir } from "@tauri-apps/api/path";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  lazy,
  Loading,
  Show,
} from "solid-js";

const LspStatusPill = lazy(() => import("@/features/lsp/LspStatusPill"), {
  export: "LspStatusPill",
});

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
  completeInline?: InlineCompletionProvider;
  reviewWrite?: (approvalId: string, approved: boolean) => Promise<void>;
}) {
  const native = isTauri();
  const { workspace, space } = workspaceTopics(native);
  const prefs = native
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;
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
  const paneRuntime = createPaneRuntime(active);
  const cwd = createMemo(() => activeTerminalCwd(active()));
  const blockTab = () => {
    const tab = active();
    return tab?.kind === "terminal" && tab.blocks;
  };
  const [home, setHome] = createSignal<string | null>(null);
  const [zen, setZen] = createSignal(false);
  const [overview, setOverview] = createSignal(false);
  const [palette, setPalette] = createSignal<
    "commands" | "files" | "content" | null
  >(null);
  const [dialog, setDialog] = createSignal<
    "editor" | "agents" | "ai-mini" | null
  >(null);
  const [assistantVisible, setAssistantVisible] = createSignal(false);
  const openAssistant = () => setAssistantVisible(true);
  const toggleAssistant = () => setAssistantVisible((open) => !open);
  const setInputMode = (mode: InputMode) => setAssistantVisible(mode === "ai");
  const [visible, setVisible] = createSignal<{
    tab: number;
    leaves: readonly number[];
  }>();
  let explorer: HTMLDivElement | undefined;
  let surface!: HTMLDivElement;
  let focusSearch: (() => void) | undefined;
  const sidebar = createSidebar(
    () =>
      explorer && {
        isFocused: () => explorer?.contains(document.activeElement) ?? false,
        focus: () => explorer?.focus(),
      },
  );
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
  const repo = repositorySummary(
    native,
    () =>
      !sidebar.collapsed() || (cwd() && (blockTab() || assistantVisible()))
        ? root()
        : null,
    environment,
  );
  createEffect(environment, (env) => {
    let current = true;
    setHome(null);
    if (native && env) {
      const read =
        env.kind === "wsl" ? commands.wslHome(env.distro) : homeDir();
      void read
        .then((path) => {
          if (current) setHome(path.replaceAll("\\", "/"));
        })
        .catch(reportError);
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
    activeTab: active,
    root,
    agents: () => entities?.value,
    assistantVisible,
    visiblePaneIds: () =>
      visible()?.tab === active()?.id ? visible()?.leaves : undefined,
    activateAgent: (notification) => {
      if (notification.source === "local") openAssistant();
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
  const [jump, setJump] = createSignal<{
    tabId: number;
    line: number;
    column?: number;
  }>();
  let navigation = 0;
  async function openEditor(path: string, line?: number, column?: number) {
    const spaceId = meta()?.id;
    if (!spaceId) return;
    const request = ++navigation;
    setJump(undefined);
    const tabId = await commands.workspaceCommand({
      kind: "openTab",
      tab: { kind: "editor", path, pin: true },
      spaceId,
      activate: true,
    });
    if (
      line !== undefined &&
      tabId !== null &&
      request === navigation &&
      spaceId === meta()?.id
    )
      setJump({ tabId, line, column });
  }
  createEffect(
    () => {
      const target = jump();
      const go = paneRuntime.editor()?.jumpTo;
      return target && go && active()?.id === target.tabId
        ? { target, go }
        : undefined;
    },
    (request) => {
      if (!request) return;
      request.go(request.target.line, request.target.column);
      setJump(undefined);
    },
  );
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
  const registry = {
    ...previews.registry,
    ...editorRegistry({
      spaceFor: (tabId) => {
        const id = editorSpaces().get(tabId);
        return id
          ? workspace()?.spaces.find((space) => space.id === id)
          : meta();
      },
      open: openEditor,
      close: (tabId) => void close.request({ kind: "tab", tabId }),
      review: props.reviewWrite,
      completeInline: props.completeInline,
    }),
    ...props.registry,
  };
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
    "tab.newEditor": () => setDialog("editor"),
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
    "explorer.toggleHidden": () => {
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
    "ai.toggleMini": () => setDialog("ai-mini"),
    "ai.askSelection": openAssistant,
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
        props.registry?.chat && blockTab()
          ? toggleAssistant
          : terminal?.toggleInput && (() => terminal.toggleInput?.()),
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
  const hasSelection = () => {
    const terminal = paneRuntime.terminal();
    return !!(
      terminal?.selection
        ? terminal.selection()
        : window.getSelection()?.toString()
    )?.trim();
  };
  const overrides = () => prefs?.value?.shortcuts;
  const shortcut = (id: keyof ShortcutHandlers) =>
    shortcutLabel(id, overrides());
  installShortcuts({
    handlers,
    user: overrides,
    isDisabled: (id, e) =>
      !!(palette() || dialog() || close.pending()) ||
      (Object.hasOwn(runtimeHandlers(), id) && !runtimeHandlers()[id]) ||
      shellShortcutDisabled(id, e, { activeTab: active(), hasSelection }),
  });
  const paletteActions = () => [
    ...(paneRuntime.editor()?.saveAs
      ? [
          {
            id: "editor.saveAs",
            title: "Save As…",
            group: "Editor",
            run: () =>
              void runPaneAction(() => paneRuntime.editor()?.saveAs?.()),
          },
        ]
      : []),
    ...SHORTCUTS.flatMap((item) => {
      const handler = handlers()[item.id];
      if (
        !handler ||
        item.id === "tab.selectByIndex" ||
        item.id.startsWith("commandPalette.") ||
        item.id === "tab.next" ||
        item.id === "tab.prev"
      )
        return [];
      return [
        {
          id: item.id,
          title: item.label,
          group: item.group,
          run: () => handler(new KeyboardEvent("keydown")),
        },
      ];
    }),
    ...(workspace()?.spaces ?? [])
      .filter((s) => s.id !== meta()?.id)
      .map((s) => ({
        id: `spaces.switch.${s.id}`,
        title: `Switch to ${s.name}`,
        group: "Spaces",
        run: () => act({ kind: "switchSpace", spaceId: s.id }),
      })),
    ...(space()?.tabs ?? [])
      .filter((t) => t.id !== active()?.id)
      .map((t) => ({
        id: `tabs.switch.${t.id}`,
        title: tabLabel(t),
        group: "Tabs",
        run: () => act({ kind: "focusTab", tabId: t.id }),
      })),
  ];
  async function openGitHistory() {
    const path = root();
    const spaceId = meta()?.id;
    if (!spaceId || !path) return;
    const info =
      repo() ?? (await commands.gitResolveRepo(path, environment() ?? null));
    if (spaceId !== meta()?.id) return;
    if (info)
      act({
        kind: "openTab",
        spaceId,
        activate: true,
        tab: {
          kind: "gitHistory",
          repoRoot: info.repoRoot,
          branch: info.branch,
        },
      });
    else reportError("No Git repository at this path.");
  }
  const shell = () => (
    <div class="relative flex h-screen flex-col overflow-hidden bg-frame text-foreground">
      <Show when={!zen()}>
        <Header
          onToggleSidebar={sidebar.toggle}
          onOpenCommandPalette={() => setPalette("commands")}
          onOpenSettings={() => settings()}
          onActivateAgent={activateAgent}
          onActivateLocalAgent={openAssistant}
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
              onNewEditor={() => setDialog("editor")}
              onLaunchAgents={() => setDialog("agents")}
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
            <div
              ref={explorer}
              tabindex={-1}
              class="h-full min-h-0 terax-panel-in"
            >
              <PaneContent
                content={{ kind: view, visible: !sidebar.collapsed() }}
                registry={registry}
              />
            </div>
          )}
        >
          <div class="h-full min-h-0 pl-0.5 pr-2">
            <div class="terax-pane flex h-full min-h-0 flex-col">
              <div ref={surface} class="relative min-h-0 flex-1">
                <For each={panels()} keyed={(tab) => tab.id}>
                  {(tab) => (
                    <Show
                      when={!tab().cold || tab().id === space()?.activeTabId}
                    >
                      <div
                        data-active-panel={String(
                          tab().id === space()?.activeTabId,
                        )}
                        hidden={tab().id !== space()?.activeTabId}
                        class={[
                          "absolute inset-0",
                          tab().kind === "terminal" && "px-3 pt-2 pb-2",
                        ]}
                      >
                        <PaneTree
                          tab={tab()}
                          visible={tab().id === space()?.activeTabId}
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
                  )}
                </For>
              </div>
              <WorkspaceInputBar
                native={native}
                block={blockTab()}
                terminal={active()?.kind === "terminal"}
                cwd={cwd()}
                home={home()}
                branch={repo()?.branch}
                assistantVisible={assistantVisible()}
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
                .then(() =>
                  env.kind === "wsl"
                    ? commands.settingsUpdate(
                        { lastWslDistro: env.distro },
                        null,
                      )
                    : null,
                )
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
          onOpenAi={toggleAssistant}
          aiShortcut={shortcut("ai.toggle")}
        />
      </Show>
      {native && <UpdaterNotice />}
      <TabSwitcherHud view={space()} controller={switcher} />
      <Show when={palette()} keyed>
        {(mode) => (
          <ShellPalette
            initialMode={mode}
            actions={paletteActions()}
            root={root()}
            env={meta()?.env ?? { kind: "local" }}
            showHidden={!!prefs?.value?.showHidden}
            onOpenFile={(path, line, column) =>
              void (
                line === undefined
                  ? previews.openFile(path)
                  : openEditor(path, line, column)
              ).catch(reportError)
            }
            onDismiss={() => setPalette(null)}
          />
        )}
      </Show>
      <Show when={dialog() === "editor" && meta()}>
        {(s) => (
          <NewFileDialog
            root={root()}
            spaceId={s().id}
            env={s().env}
            dismiss={() => setDialog(null)}
          />
        )}
      </Show>
      <Show when={dialog() === "agents"}>
        <ShellDialog title="Launch agents" onDismiss={() => setDialog(null)}>
          <Show when={meta()}>
            {(s) => (
              <AgentLauncher
                spaceId={s().id}
                cwd={root()}
                commands={prefs?.value?.agentLaunchCommands}
                onBack={() => setDialog(null)}
                onLaunched={() => setDialog(null)}
              />
            )}
          </Show>
        </ShellDialog>
      </Show>
      <Show when={dialog() === "ai-mini"}>
        <ShellDialog title="AI mini window" onDismiss={() => setDialog(null)}>
          <p class="text-xs text-muted-foreground">
            The AI mini window is pending.
          </p>
          <Button variant="ghost" onClick={() => setDialog(null)}>
            Close
          </Button>
        </ShellDialog>
      </Show>
      <CloseDialog
        plan={close.pending()}
        tabs={space()?.tabs ?? []}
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
