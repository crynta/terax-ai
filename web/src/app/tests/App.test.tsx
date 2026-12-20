import { App } from "@/app/App";
import { type ClosePlan, commands } from "@/core/commands";
import { commands as keys } from "@/core/settingsBindings";
import { useTopic } from "@/core/state";
import type { StateValue } from "@/core/stream";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { homeDir } from "@tauri-apps/api/path";
import { createSignal, flush, onSettled } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/event", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/event")>()),
  listen: vi.fn(async () => vi.fn()),
}));
vi.mock("@/features/theme/ThemeProvider", () => ({
  useTheme: () => ({ themeId: "terax-default", customThemes: [] }),
}));
vi.mock("@tauri-apps/api/path", () => ({
  homeDir: vi.fn(async () => "/home"),
}));
vi.mock("@/core/state", () => ({
  useTopic: vi.fn(),
  useStateStreamToken: () => () => "session",
}));
vi.mock("@/features/settings/appearance/themeEditBridge", () => ({
  installThemeEditing: vi.fn(),
}));
const pendingClose = vi.hoisted(() =>
  vi.fn<() => ClosePlan | null>(() => null),
);
const cancelClose = vi.hoisted(() => vi.fn());
vi.mock("@/app/windowLifecycle", () => ({
  createWindowLifecycle: () => ({
    close: { pending: pendingClose, request: vi.fn(), cancel: cancelClose },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    openSettingsWindow: vi.fn(async () => null),
    controlFrontendReady: vi.fn(async () => {}),
    workspaceCommand: vi.fn(async () => null),
    wslHome: vi.fn(),
    scmGetTarget: vi.fn(async () => null),
    scmPlanContext: vi.fn(async () => ({
      live: true,
      summaryPath: "/work",
      graphPath: "/work",
    })),
    fsWarmIndex: vi.fn(async () => null),
    paletteQuery: vi.fn(),
    paletteRecordUse: vi.fn(async () => null),
    scmOpen: vi.fn(async () => ({ summaryTopic: "git:1", repoRoot: "/work" })),
    ptyShellName: vi.fn(async () => "sh"),
  },
}));

vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsKeyMasks: vi.fn(async () => []) },
}));

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
      unobserve() {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  pendingClose.mockReturnValue(null);
  vi.unstubAllGlobals();
});

it("only uses the home of the active environment for a space without a root", async () => {
  const [id, switchSpace] = createSignal("local");
  let finishDebian!: (path: string) => void;
  vi.mocked(homeDir).mockResolvedValueOnce("C:\\Users\\dev");
  vi.mocked(commands.wslHome)
    .mockResolvedValueOnce("/home/ubuntu")
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finishDebian = resolve;
      }),
    );
  vi.mocked(useTopic).mockImplementation((name) => {
    if (name === "workspace")
      return {
        get value() {
          return {
            activeId: id(),
            spaces: [
              {
                id: "local",
                name: "Desktop",
                root: null,
                env: { kind: "local" },
              },
              {
                id: "project",
                name: "Project",
                root: "C:/work",
                env: { kind: "local" },
              },
              ...["Ubuntu", "Debian"].map((distro) => ({
                id: distro,
                name: distro,
                root: null,
                env: { kind: "wsl", distro },
              })),
            ],
          };
        },
      };
    if (name.startsWith("space:"))
      return { value: { tabs: [], tabMru: [], activeTabId: null } };
    return {};
  });
  render(() => <App registry={{ explorer: () => null }} />);
  const roots = (space: string) =>
    vi
      .mocked(commands.scmPlanContext)
      .mock.calls.filter(([spaceId]) => spaceId === space)
      .map(([, , input]) => input.explorerRoot);
  await vi.waitFor(() => expect(roots("local")).toContain("C:/Users/dev"));
  switchSpace("Ubuntu");
  flush();
  await vi.waitFor(() => expect(roots("Ubuntu")).toContain("/home/ubuntu"));
  expect(roots("Ubuntu")).toEqual([null, "/home/ubuntu"]);
  switchSpace("Debian");
  flush();
  expect(roots("Debian")).toEqual([null]);
  expect(commands.wslHome).toHaveBeenLastCalledWith("Debian");
  switchSpace("project");
  flush();
  finishDebian("/home/debian");
  await Promise.resolve();
  flush();
  expect(roots("project")).toEqual(["C:/work"]);
  switchSpace("local");
  flush();
  expect(roots("local").at(-1)).toBe("/home");
  expect(homeDir).toHaveBeenCalledTimes(2);
  fireEvent.keyDown(document.body, { key: "t", ctrlKey: true, shiftKey: true });
  expect(commands.workspaceCommand).toHaveBeenCalledWith(
    expect.objectContaining({
      kind: "openTab",
      spaceId: "local",
      tab: expect.objectContaining({ kind: "terminal", cwd: "/home" }),
    }),
  );
});

it("renders Rust selection, commits the keyboard switcher on modifier release, and keeps repository demand stable across snapshots", async () => {
  const [revision, setRevision] = createSignal(0);
  const [selected, setSelected] = createSignal(1);
  vi.mocked(useTopic).mockImplementation((name) => {
    if (name === "workspace")
      return {
        get value() {
          revision();
          return {
            activeId: "a",
            spaces: [
              {
                id: "a",
                name: "Project",
                root: "/work",
                env: { kind: "local" },
              },
            ],
          };
        },
      };
    if (name === "space:a")
      return {
        get value() {
          return {
            activeTabId: selected(),
            tabMru: [1, 2],
            tabs: [1, 2].map((id) => ({
              id,
              kind: "editor",
              title: `File ${id}`,
              path: `/work/${id}.txt`,
              preview: false,
              cold: false,
              dirty: false,
              overrideLanguage: null,
            })),
          };
        },
      };
    return {};
  });
  const view = render(() => (
    <App registry={{ explorer: () => <div>Files</div>, editor: () => null }} />
  ));
  await vi.waitFor(() => expect(useTopic).toHaveBeenCalledWith("git:1"));
  const first = view.getByRole("tab", { name: "File 1" });
  const second = view.getByRole("tab", { name: "File 2" });
  expect(first.getAttribute("aria-selected")).toBe("true");
  fireEvent.keyDown(window, { key: "Tab", ctrlKey: true });
  flush();
  expect(commands.workspaceCommand).not.toHaveBeenCalled();
  fireEvent.keyUp(window, { key: "Control" });
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "focusTab",
    tabId: 2,
  });
  expect(first.getAttribute("aria-selected")).toBe("true");
  setSelected(2);
  setRevision(1);
  flush();
  expect(second.getAttribute("aria-selected")).toBe("true");
  expect(homeDir).toHaveBeenCalledTimes(1);
  expect(commands.scmOpen).toHaveBeenCalledTimes(1);
  expect(
    vi.mocked(useTopic).mock.calls.filter(([topic]) => topic === "git:1"),
  ).toHaveLength(1);
});

it("keeps the same editor and undo history when its owning space becomes inactive", async () => {
  const [spaceId, selectSpace] = createSignal("a");
  const file = {
    kind: "editor",
    id: 9,
    title: "file.txt",
    path: "/a/file.txt",
    cold: false,
    dirty: true,
    preview: false,
    overrideLanguage: null,
  };
  const another = {
    kind: "preview",
    id: 12,
    title: "Preview",
    url: "",
    cold: false,
  };
  vi.mocked(useTopic).mockImplementation((name) => {
    if (name === "workspace")
      return {
        get value() {
          return {
            activeId: spaceId(),
            spaces: ["a", "b"].map((id) => ({
              id,
              name: id,
              root: `/${id}`,
              env: { kind: "local" },
            })),
            openEditors: [{ spaceId: "a", tab: file }],
          };
        },
      };
    if (name === "space:a")
      return { value: { tabs: [file], tabMru: [9], activeTabId: 9 } };
    if (name === "space:b")
      return { value: { tabs: [another], tabMru: [12], activeTabId: 12 } };
    return {};
  });
  let mounts = 0;
  const view = render(() => (
    <App
      registry={{
        editor: () => {
          mounts++;
          return <textarea aria-label="Draft" />;
        },
      }}
    />
  ));
  const input = view.getByRole("textbox", {
    name: "Draft",
  }) as HTMLTextAreaElement;
  input.value = "unsaved change";
  selectSpace("b");
  flush();
  expect(view.queryByRole("textbox", { name: "Draft" })).toBeNull();
  selectSpace("a");
  flush();
  expect(view.getByRole("textbox", { name: "Draft" })).toBe(input);
  expect(input.value).toBe("unsaved change");
  expect(mounts).toBe(1);
});

it("masks the shared terminal canvas in the same update that reveals the editor", () => {
  const [selected, select] = createSignal(1);
  const tabs = [
    ...[1, 2].map((id) => ({
      id,
      kind: "terminal",
      title: "Shell",
      activeLeafId: id,
      tree: { kind: "leaf", id, cwd: "/work", slotId: null },
      cold: false,
    })),
    {
      kind: "editor",
      id: 3,
      title: "file.ts",
      path: "/work/file.ts",
      cold: false,
    },
  ];
  vi.mocked(useTopic).mockImplementation((name) => {
    if (name === "workspace")
      return {
        value: {
          activeId: "a",
          spaces: [
            { id: "a", name: "Project", root: "/work", env: { kind: "local" } },
          ],
        },
      };
    if (name === "space:a")
      return {
        get value() {
          return { tabs, activeTabId: selected(), tabMru: [1, 2, 3] };
        },
      };
    return {};
  });
  const ui = render(() => (
    <App
      registry={{
        terminal: () => null,
        editor: () => <textarea aria-label="File" />,
      }}
    />
  ));
  const area = ui.container.querySelector<HTMLElement>("[data-terminal-area]");
  if (!area) throw new Error("Missing shared terminal layer");
  const canvas = document.createElement("canvas");
  canvas.style.visibility = "visible";
  area.append(canvas);
  for (const id of [2, 3, 1, 3, 2]) {
    select(id);
    flush();
    expect(!!ui.queryByRole("textbox", { name: "File" })).toBe(id === 3);
    expect(area.classList.contains("opacity-0")).toBe(id === 3);
    expect(area.hidden).toBe(false);
    expect(ui.container.querySelector("[data-terminal-area] canvas")).toBe(
      canvas,
    );
    expect(canvas.style.visibility).toBe("visible");
  }
});

it("keeps an inactive editor pane mounted so embedded previews keep state", () => {
  const [selected, select] = createSignal(3);
  const tabs: readonly StateValue[] = [
    {
      id: 1,
      kind: "terminal",
      title: "Shell",
      activeLeafId: 1,
      tree: { kind: "leaf", id: 1, cwd: "/work", slotId: null },
      cold: false,
    },
    {
      kind: "editor",
      id: 3,
      title: "doc.pdf",
      path: "/work/doc.pdf",
      cold: false,
    },
  ];
  vi.mocked(useTopic).mockImplementation((name) => {
    if (name === "workspace")
      return {
        value: {
          activeId: "a",
          spaces: [
            { id: "a", name: "Project", root: "/work", env: { kind: "local" } },
          ],
        },
      };
    if (name === "space:a")
      return {
        get value() {
          return { tabs, activeTabId: selected(), tabMru: [3, 1] };
        },
      };
    return {};
  });
  const ui = render(() => (
    <App
      registry={{
        terminal: () => null,
        editor: () => (
          <iframe title="doc.pdf" src="asset://localhost/work/doc.pdf" />
        ),
      }}
    />
  ));

  const frame = () => ui.getByTitle("doc.pdf") as HTMLIFrameElement;
  const initialFrame = frame();
  expect(initialFrame.getAttribute("src")).toBe(
    "asset://localhost/work/doc.pdf",
  );
  const panel = () =>
    frame().closest("[data-active-panel]") as HTMLElement | null;

  select(1);
  flush();
  expect(frame()).toBe(initialFrame);
  expect(initialFrame.isConnected).toBe(true);
  expect(initialFrame.getAttribute("src")).toBe(
    "asset://localhost/work/doc.pdf",
  );
  expect(panel()?.getAttribute("data-active-panel")).toBe("false");
  expect(panel()?.getAttribute("aria-hidden")).toBe("true");
  expect(panel()?.hasAttribute("inert")).toBe(true);
  expect(panel()?.hidden).toBe(false);

  select(3);
  flush();
  expect(frame()).toBe(initialFrame);
  expect(initialFrame.isConnected).toBe(true);
  expect(initialFrame.getAttribute("src")).toBe(
    "asset://localhost/work/doc.pdf",
  );
  expect(panel()?.getAttribute("data-active-panel")).toBe("true");
  expect(panel()?.hasAttribute("inert")).toBe(false);
});

it("routes real palette selections to the focused terminal and registered explorer", async () => {
  const leaf = (id: number) => ({
    kind: "leaf",
    id,
    cwd: "/work",
    slotId: null,
  });
  const tabs = [
    {
      id: 1,
      title: "Shell",
      kind: "terminal",
      activeLeafId: 3,
      blocks: false,
      private: false,
      cold: false,
      cwd: "/work",
      customTitle: null,
      tree: {
        kind: "split",
        id: 8,
        dir: "row",
        ratios: [0.5, 0.5],
        children: [leaf(2), leaf(3)],
      },
    },
  ];
  vi.mocked(useTopic).mockImplementation(
    (name): ReturnType<typeof useTopic> => {
      if (name === "workspace")
        return {
          value: {
            activeId: "a",
            spaces: [
              {
                id: "a",
                name: "Project",
                root: "/work",
                env: { kind: "local" },
              },
            ],
          },
        };
      if (name === "space:a")
        return { value: { activeTabId: 1, tabMru: [1], tabs } };
      return {};
    },
  );
  vi.mocked(commands.paletteQuery).mockImplementation(
    async (query, _scope, generation) => ({
      generation,
      rows: !query
        ? null
        : query.query.startsWith(">")
          ? { mode: "history", rows: ["git status"] }
          : { mode: "commands", rows: ["explorer.search"] },
    }),
  );
  const insert = vi.fn();
  const focusSearch = vi.fn();
  const view = render(() => (
    <App
      registry={{
        terminal(props) {
          onSettled(() =>
            props.registerCapabilities({
              insertCommand: (text) => insert(props.leaf.id, text),
            }),
          );
          return <span>{props.leaf.id}</span>;
        },
        explorer(props) {
          onSettled(() => props.registerSearch?.(focusSearch));
          return <input aria-label="Explorer filter" />;
        },
      }}
    />
  ));
  const trigger = view.getByRole("button", { name: "Command palette" });
  trigger.focus();
  fireEvent.click(trigger);
  await vi.dynamicImportSettled();
  flush();
  const input = await screen.findByRole("combobox");
  await vi.waitFor(() => expect(document.activeElement).toBe(input));
  fireEvent.keyDown(input, { key: "o", ctrlKey: true, shiftKey: true });
  flush();
  expect(screen.getByRole("combobox")).toBe(input);
  expect(input.getAttribute("placeholder")).toMatch(/Go to file/);
  fireEvent.keyDown(input, { key: "p", ctrlKey: true, shiftKey: true });
  flush();
  fireEvent.input(input, { target: { value: ">git" } });
  await screen.findByRole("option", { name: "git status" });
  fireEvent.keyDown(input, { key: "Enter" });
  await vi.waitFor(() =>
    expect(insert).toHaveBeenCalledExactlyOnceWith(3, "git status"),
  );
  await vi.waitFor(() => expect(document.activeElement).toBe(trigger));
  fireEvent.click(trigger);
  const reopened = await screen.findByRole("combobox");
  await vi.waitFor(() => expect(document.activeElement).toBe(reopened));
  const search = await screen.findByRole("option", {
    name: /Search files by name/,
  });
  const resultRows = screen.getAllByRole("option");
  const index = resultRows.indexOf(search);
  expect(index).toBeGreaterThanOrEqual(0);
  fireEvent.keyDown(reopened, { key: "Home" });
  flush();
  for (let step = 0; step < index; step += 1) {
    fireEvent.keyDown(reopened, { key: "ArrowDown" });
    flush();
  }
  expect(reopened.getAttribute("aria-activedescendant")).toBe(search.id);
  fireEvent.keyDown(reopened, { key: "Enter" });
  await vi.waitFor(() => expect(focusSearch).toHaveBeenCalledOnce());
  expect(commands.paletteRecordUse).toHaveBeenCalledExactlyOnceWith(
    "explorer.search",
  );
});

it("anchors the agent launcher to the plus menu and restores its keyboard flow", async () => {
  vi.mocked(useTopic).mockImplementation((topic) =>
    topic === "workspace"
      ? {
          value: {
            activeId: "a",
            spaces: [
              {
                id: "a",
                name: "Project",
                root: "/work",
                env: { kind: "local" },
              },
            ],
          },
        }
      : {},
  );

  render(() => <App registry={{ explorer: () => null }} />);
  const trigger = screen.getByRole("button", { name: "New tab" });
  const bounds = vi.spyOn(trigger, "getBoundingClientRect");
  const selectAgents = async () => {
    const menu = await screen.findByRole("menu");
    const item = screen.getByRole("menuitem", { name: "Agents" });
    const first = screen.getByRole("menuitem", { name: "Terminal" });
    await vi.waitFor(() => expect(document.activeElement).toBe(first));
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(item);
    fireEvent.keyDown(item, { key: "Enter" });
    await vi.dynamicImportSettled();
    flush();
    return screen.findByRole("dialog", { name: "Launch agents" });
  };

  trigger.focus();
  fireEvent.click(trigger);
  const launcher = await selectAgents();
  expect(launcher.classList.contains("w-[340px]")).toBe(true);
  await vi.waitFor(() => {
    expect(launcher.getAttribute("data-placement")).toBe("bottom-start");
    expect(bounds).toHaveBeenCalled();
  });
  const back = await screen.findByRole("button", {
    name: "Back to new tab menu",
  });
  back.focus();
  fireEvent.click(back);
  expect(await screen.findByRole("menu")).toBeTruthy();
  expect(launcher.isConnected).toBe(false);

  const reopened = await selectAgents();
  await screen.findByRole("button", { name: "Back to new tab menu" });
  await vi.waitFor(() =>
    expect(reopened.contains(document.activeElement)).toBe(true),
  );
  const focused = document.activeElement;
  if (!focused) throw new Error("The agent launcher did not receive focus");
  fireEvent.keyDown(focused, { key: "Escape" });
  fireEvent.keyUp(focused, { key: "Escape" });
  await vi.waitFor(() => {
    expect(screen.queryByRole("dialog", { name: "Launch agents" })).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });
  expect(screen.queryByRole("menu")).toBeNull();

  vi.mocked(commands.paletteQuery).mockImplementation(
    async (query, _scope, generation) => ({
      generation,
      rows: query
        ? {
            mode: "commands",
            rows: query.query === "Launch agents" ? ["agent.launch"] : [],
          }
        : null,
    }),
  );
  fireEvent.click(screen.getByRole("button", { name: "Command palette" }));
  const search = await screen.findByRole("combobox");
  fireEvent.input(search, { target: { value: "Launch agents" } });
  await screen.findByRole("option", { name: "Launch agents" });
  fireEvent.keyDown(search, { key: "Enter" });
  const modal = await screen.findByRole("dialog", { name: "Launch agents" });
  expect(modal.getAttribute("aria-modal")).toBe("true");
});

it("attaches a terminal renderer to the Rust-provisioned managed agent tab", async () => {
  const terminalTab = {
    id: 40,
    title: "Managed agent",
    kind: "terminal",
    activeLeafId: 91,
    blocks: false,
    private: false,
    cold: false,
    cwd: "/work",
    customTitle: null,
    tree: { kind: "leaf", id: 91, cwd: "/work", slotId: null },
  } as const;
  const [managed, setManaged] = createSignal(false);
  const [dropTarget] = createSignal<number | null>(null);
  vi.mocked(useTopic).mockImplementation(
    (name): ReturnType<typeof useTopic> => {
      if (name === "workspace")
        return {
          value: {
            activeId: "a",
            spaces: [
              {
                id: "a",
                name: "Project",
                root: "/work",
                env: { kind: "local" },
              },
            ],
          },
        };
      if (name === "settings") return { value: { lspActivation: {} } };
      if (name === "space:a")
        return {
          get value() {
            return managed()
              ? { activeTabId: 40, tabMru: [40], tabs: [terminalTab] }
              : { activeTabId: null, tabMru: [], tabs: [] };
          },
        };
      return {};
    },
  );
  const view = render(() => (
    <App
      terminals={() => ({
        Terminal: (props) => <span>{`PTY leaf ${props.leaf.id}`}</span>,
        launch: vi.fn(),
        dispose: vi.fn(),
        Prompt: () => null,
        pathDrop: {
          target: dropTarget,
          updateTarget: () => false,
          dropPath: () => false,
          clearTarget: () => {},
        },
      })}
      registry={{ explorer: () => null }}
    />
  ));
  expect(view.queryByText("PTY leaf 91")).toBeNull();
  setManaged(true);
  flush();
  expect(await view.findByText("PTY leaf 91")).toBeTruthy();
});

function renderWithPendingProviderCheck() {
  vi.mocked(useTopic).mockImplementation((name) =>
    name === "settings" ? { value: { lspActivation: {} } } : {},
  );
  let finish = () => {};
  vi.mocked(keys.settingsKeyMasks).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve([]);
      }),
  );
  const ui = render(() => <App registry={{ explorer: () => null }} />);
  return { ui, finish };
}

it.each([true, false])(
  "opens setup after a late check only if the conversation is still requested (open: %s)",
  async (open) => {
    const { ui, finish } = renderWithPendingProviderCheck();
    const toggle = () => {
      fireEvent.keyDown(document.body, {
        key: "<",
        code: "Comma",
        ctrlKey: true,
        shiftKey: true,
      });
      flush();
    };
    toggle();
    if (!open) toggle();
    expect(commands.openSettingsWindow).not.toHaveBeenCalled();
    finish();
    await Promise.resolve();
    flush();
    if (open) await ui.findByRole("button", { name: "Connect provider" });
    expect(commands.openSettingsWindow).toHaveBeenCalledTimes(open ? 1 : 0);
  },
);

it("closes provider setup with the assistant shortcut and ignores a late availability check", async () => {
  const { ui, finish } = renderWithPendingProviderCheck();
  const toggle = () => {
    fireEvent.keyDown(document.body, {
      key: "i",
      ctrlKey: true,
      shiftKey: true,
    });
    flush();
  };
  const state = () =>
    ui.container
      .querySelector("[data-ai-input-bar]")
      ?.getAttribute("data-state");
  fireEvent.click(await ui.findByTitle("Open AI agent"));
  flush();
  expect(state()).toBe("open");
  toggle();
  expect(state()).toBe("closed");
  finish();
  await Promise.resolve();
  flush();
  expect(commands.openSettingsWindow).not.toHaveBeenCalled();
  toggle();
  await ui.findByRole("button", { name: "Connect provider" });
  expect(commands.openSettingsWindow).toHaveBeenCalledTimes(1);
  toggle();
  expect(state()).toBe("closed");
  expect(commands.openSettingsWindow).toHaveBeenCalledTimes(1);
  toggle();
  fireEvent.click(await ui.findByRole("button", { name: "Close AI panel" }));
  flush();
  expect(state()).toBe("closed");
});

it.each(["editor", "terminal", "git-history"] as const)(
  "dismisses provider setup in %s without opening find",
  async (kind) => {
    const tab = {
      id: 8,
      kind,
      title: "Work",
      cold: false,
      ...(kind === "terminal"
        ? {
            activeLeafId: 9,
            blocks: false,
            private: false,
            cwd: "/work",
            customTitle: null,
            tree: { kind: "leaf", id: 9, cwd: "/work", slotId: null },
          }
        : kind === "editor"
          ? {
              path: "/work/notes.txt",
              dirty: false,
              preview: false,
              overrideLanguage: null,
            }
          : { repoRoot: "/work" }),
    };
    vi.mocked(useTopic).mockImplementation(
      (name): ReturnType<typeof useTopic> => {
        if (name === "workspace") {
          return {
            value: {
              activeId: "a",
              spaces: [
                {
                  id: "a",
                  name: "Project",
                  root: "/work",
                  env: { kind: "local" },
                },
              ],
            },
          };
        }
        if (name === "space:a")
          return { value: { tabs: [tab], tabMru: [8], activeTabId: 8 } };
        if (name === "settings")
          return { value: { lspActivation: {}, lspCustomServers: [] } };
        return {};
      },
    );
    const focus = vi.fn();
    const openSearch = vi.fn();
    const search = <K extends typeof kind>(kind: K) => ({
      kind,
      focus,
      open: openSearch,
      setQuery: vi.fn(),
      clearQuery: vi.fn(),
    });
    const ui = render(() => (
      <App
        registry={{
          explorer: () => null,
          editor(props) {
            const capabilities = { search: search("editor"), openSearch };
            onSettled(() => props.registerCapabilities(capabilities));
            return <span>Pane</span>;
          },
          terminal(props) {
            onSettled(() =>
              props.registerCapabilities({ search: search("terminal") }),
            );
            return <span>Pane</span>;
          },
          "git-history"(props) {
            onSettled(() =>
              props.registerCapabilities({ search: search("git-history") }),
            );
            return <span>Pane</span>;
          },
        }}
      />
    ));
    await ui.findByText("Pane");
    fireEvent.click(ui.getByTitle("Open AI agent"));
    const close = await ui.findByRole("button", { name: "Close AI panel" });
    expect(focus).not.toHaveBeenCalled();
    fireEvent.click(close);
    flush();
    expect(focus).toHaveBeenCalledTimes(kind === "git-history" ? 0 : 1);
    expect(openSearch).not.toHaveBeenCalled();
  },
);

it("opens Models and shows Connect provider until a cloud key or a local model is configured", async () => {
  const [local, setLocal] = createSignal(false);
  vi.mocked(useTopic).mockImplementation((name) => {
    if (name === "settings")
      return {
        get value() {
          return {
            ollamaBaseURL: "http://localhost:11434",
            ollamaModelId: local() ? "local-chat" : "",
            lspActivation: {},
          };
        },
      };
    return {};
  });
  const chat = vi.fn(() => <textarea aria-label="Local composer" />);
  const ui = render(() => <App registry={{ chat, explorer: () => null }} />);
  await vi.waitFor(() => expect(keys.settingsKeyMasks).toHaveBeenCalledOnce());
  fireEvent.click(ui.getByTitle("Open AI agent"));
  await ui.findByText("Connect provider");
  expect(commands.openSettingsWindow).toHaveBeenCalledWith("models");
  expect(chat).not.toHaveBeenCalled();
  setLocal(true);
  flush();
  await ui.findByLabelText("Local composer");
  expect(ui.queryByTitle("Open AI agent")).toBeNull();
  fireEvent.click(ui.getByLabelText("Open AI chat window"));
  flush();
  fireEvent.click(ui.getByLabelText("Close AI panel"));
  flush();
  fireEvent.click(ui.getByTitle("Open AI agent"));
  flush();
  expect(ui.getByLabelText("Close AI chat window")).toBeTruthy();
  expect(chat).toHaveBeenCalledOnce();
});

it("names an unsaved editor in an inactive space and blocks global shortcuts during the close prompt", async () => {
  const editor = {
    id: 8,
    kind: "editor",
    title: "other.txt",
    path: "/other.txt",
    dirty: true,
    cold: false,
    preview: false,
    overrideLanguage: null,
  };
  vi.mocked(useTopic).mockImplementation((topic) =>
    topic === "workspace"
      ? {
          value: {
            activeId: "a",
            spaces: [
              { id: "a", name: "A", root: "/a", env: { kind: "local" } },
              { id: "b", name: "B", root: "/b", env: { kind: "local" } },
            ],
            openEditors: [{ spaceId: "b", tab: editor }],
          },
        }
      : {},
  );
  const [plan, setPlan] = createSignal<ClosePlan | null>({
    target: {
      kind: "deletedPaths",
      env: { kind: "local" },
      paths: ["/other.txt"],
      dirty: true,
    },
    closeTabIds: [8],
    leafIds: [],
    busyLeafIds: [],
    dirtyTabIds: [8],
    affectedSpaceIds: ["b"],
    closeWindow: false,
  });
  pendingClose.mockImplementation(plan);
  cancelClose.mockImplementationOnce(() => setPlan(null));
  render(() => <App registry={{ editor: () => null, explorer: () => null }} />);
  await vi.dynamicImportSettled();
  flush();

  const dialog = await screen.findByRole("alertdialog", {
    name: "Unsaved Changes",
  });
  expect(dialog.textContent).toContain('"other.txt" has unsaved changes');
  const cancel = screen.getByRole("button", { name: "Cancel" });
  await vi.waitFor(() => expect(document.activeElement).toBe(cancel));
  const newTab = { key: "t", ctrlKey: true, shiftKey: true };
  fireEvent.keyDown(cancel, newTab);
  fireEvent.keyUp(cancel, newTab);
  fireEvent.keyUp(cancel, { key: "Shift", ctrlKey: true });
  fireEvent.keyUp(cancel, { key: "Control" });
  expect(commands.workspaceCommand).not.toHaveBeenCalled();

  fireEvent.keyDown(cancel, { key: "Escape" });
  flush();
  expect(cancelClose).toHaveBeenCalledOnce();
  expect(screen.queryByRole("alertdialog")).toBeNull();
  fireEvent.keyDown(document.body, newTab);
  expect(commands.workspaceCommand).toHaveBeenCalledWith(
    expect.objectContaining({ kind: "openTab", spaceId: "a" }),
  );
});
