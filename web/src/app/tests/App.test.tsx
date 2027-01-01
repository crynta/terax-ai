import { App } from "@/app/App";
import {
  type ClosePlan,
  commands,
  type UpdaterStatus_Serialize,
  type Welcome,
} from "@/core/commands";
import { IS_MAC } from "@/core/platform";
import { commands as keys } from "@/core/settingsBindings";
import { useTopic } from "@/core/state";
import type { StateValue } from "@/core/stream";
import { toast } from "@/ui/toast";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { listen } from "@tauri-apps/api/event";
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
const requestClose = vi.hoisted(() => vi.fn());
vi.mock("@/app/windowLifecycle", () => ({
  createWindowLifecycle: () => ({
    close: {
      pending: pendingClose,
      request: requestClose,
      cancel: cancelClose,
    },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    openSettingsWindow: vi.fn(async () => null),
    settingsUpdate: vi.fn(async () => 1),
    controlFrontendReady: vi.fn(async () => {}),
    workspaceCommand: vi.fn(async () => null),
    workspacePane: vi.fn(async () => null),
    workspaceProjectIcon: vi.fn(async () => null),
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
    lspDetect: vi.fn(async () => "/bin/agent"),
  },
}));

vi.mock("@/core/settingsBindings", () => ({
  commands: {
    settingsKeyMasks: vi.fn(async () => []),
    settingsAgentSetup: vi.fn(() => new Promise(() => {})),
  },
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

it("updates the bell on return without opening a dialog or intercepting terminal keys", async () => {
  const left = Date.now() - 3_600_000;
  const [back, returnToApp] = createSignal(false);
  vi.mocked(useTopic).mockImplementation(
    (name): ReturnType<typeof useTopic> => {
      if (name === "workspace")
        return {
          value: {
            activeId: "local",
            spaces: [
              {
                id: "local",
                name: "Desktop",
                root: "/work",
                env: { kind: "local" },
              },
            ],
          },
        };
      if (name.startsWith("space:"))
        return { value: { tabs: [], tabMru: [], activeTabId: null } };
      if (name === "attention")
        return {
          get value() {
            return {
              seq: back() ? 2 : 1,
              awaySince: back() ? null : left,
              needsCount: back() ? 1 : 0,
              lines: back()
                ? [
                    {
                      id: "p",
                      subject: "p",
                      version: 1,
                      at: left + 3000,
                      group: "needs",
                      kind: "approval",
                      clauses: [],
                      target: { kind: "prompt", agent: "worker", prompt: "p" },
                    },
                  ]
                : [],
              working: [],
              quiet: [],
              unchecked: [],
            };
          },
        };
      return {};
    },
  );
  render(() => (
    <>
      <textarea aria-label="Shell input" />
      <App registry={{ explorer: () => null }} />
    </>
  ));
  const shell = screen.getByRole("textbox", { name: "Shell input" });
  shell.focus();
  const keys = vi.fn();
  shell.addEventListener("keydown", keys);
  expect(screen.getByRole("button", { name: "For you" })).toBeTruthy();
  returnToApp(true);
  flush();
  await vi.dynamicImportSettled();
  flush();
  expect(
    screen
      .getByRole("button", { name: "For you, 1 waiting" })
      .getAttribute("aria-expanded"),
  ).toBe("false");
  expect(
    screen.queryByRole("dialog", { name: "While you were away" }),
  ).toBeNull();
  expect(document.activeElement).toBe(shell);
  fireEvent.keyDown(shell, { key: "Escape" });
  fireEvent.keyDown(shell, { key: "Enter" });
  fireEvent.keyDown(shell, { key: "c", ctrlKey: true });
  expect(keys).toHaveBeenCalledTimes(3);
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

it("says how to leave zen mode and keeps a place to drag the window by", () => {
  const notify = vi.spyOn(toast, "message").mockImplementation(() => "zen");
  const view = render(() => <App registry={{ explorer: () => null }} />);
  const toggle = () =>
    fireEvent.keyDown(document.body, {
      key: '"',
      code: "Quote",
      ctrlKey: true,
      shiftKey: true,
    });
  const header = () => view.queryByRole("button", { name: "Settings" });
  expect(header()).not.toBeNull();
  toggle();
  flush();
  expect(header()).toBeNull();
  expect(
    view.container.querySelector("[data-tauri-drag-region]"),
  ).not.toBeNull();
  expect(notify).toHaveBeenCalledExactlyOnceWith(
    expect.stringMatching(/^Press .+ to leave zen mode$/),
    { id: "zen" },
  );
  toggle();
  flush();
  expect(header()).not.toBeNull();
  notify.mockRestore();
});

it("keeps local tabs, the shell shortcut and the workspace button on separate paths", async () => {
  const [selected, select] = createSignal(2);
  const terminal = (id: number, cwd: string) => ({
    id,
    cwd,
    kind: "terminal",
    title: "zsh",
    customTitle: null,
    cold: true,
    blocks: false,
    private: false,
    tree: { kind: "leaf", id, cwd, slotId: null },
    activeLeafId: id,
  });
  const tabs = [
    terminal(1, "/work/harbor"),
    {
      id: 2,
      kind: "editor",
      title: "board.ts",
      path: "/work/harbor/src/board.ts",
      dirty: true,
      preview: false,
      cold: false,
      overrideLanguage: null,
    },
    terminal(3, "/work/lantern"),
  ];
  vi.mocked(useTopic).mockImplementation((topic) => {
    if (topic === "workspace")
      return {
        value: {
          activeId: "a",
          spaces: [
            { id: "a", name: "Desktop", root: "/work", env: { kind: "local" } },
          ],
        },
      };
    if (topic === "space:a")
      return {
        get value() {
          return {
            tabs,
            tabMru: [selected(), 3, 1],
            activeTabId: selected(),
            tabGroups: [{ tabs: [1, 2], activeTabId: 2 }],
          };
        },
      };
    return {};
  });
  let mounted = 0;
  const view = render(() => (
    <App
      registry={{
        explorer: () => null,
        editor: () => {
          mounted++;
          return <textarea aria-label="Draft" />;
        },
        terminal: () => null,
      }}
    />
  ));
  const input = view.getByLabelText("Draft") as HTMLTextAreaElement;
  input.value = "keep this edit";
  expect(
    view
      .getByRole("tablist", { name: "Workspaces" })
      .querySelectorAll("[role=tab]"),
  ).toHaveLength(2);
  expect(
    view
      .getByRole("tablist", { name: "Workspace tabs" })
      .querySelectorAll("[role=tab]"),
  ).toHaveLength(2);
  fireEvent.keyDown(document.body, { key: "t", ctrlKey: true, shiftKey: true });
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith(
    expect.objectContaining({
      kind: "openTab",
      tab: expect.objectContaining({ kind: "terminal", cwd: "/work/harbor" }),
    }),
  );
  fireEvent.click(view.getByRole("button", { name: "New workspace" }));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "openWorkspace",
    spaceId: "a",
    cwd: "/work",
  });
  select(3);
  flush();
  fireEvent.click(view.getByRole("tab", { name: "harbor" }));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "focusTab",
    tabId: 2,
  });
  select(2);
  flush();
  expect(view.getByLabelText("Draft")).toBe(input);
  expect(input.value).toBe("keep this edit");
  expect(mounted).toBe(1);
});

it("keeps local actions, typing and zoom in the chosen card across checkouts", async () => {
  const [current, focus] = createSignal(1);
  const shell = (id: number, cwd: string) => ({
    id,
    kind: "terminal",
    title: "zsh",
    customTitle: null,
    cold: false,
    blocks: false,
    private: false,
    tree: { kind: "leaf", id, cwd, slotId: null },
    activeLeafId: id,
    cwd,
  });
  const tabs = [shell(1, "/left"), shell(2, "/right"), shell(3, "/hidden")];
  const layout = {
    kind: "split",
    id: 9,
    dir: "row",
    ratios: [0.5, 0.5],
    children: [
      { kind: "card", tabs: [1, 3], activeTabId: 1 },
      { kind: "card", tabs: [2], activeTabId: 2 },
    ],
  };
  vi.mocked(useTopic).mockImplementation((topic) => {
    if (topic === "workspace")
      return {
        value: {
          activeId: "a",
          spaces: [
            { id: "a", name: "Desktop", root: "/home", env: { kind: "local" } },
          ],
        },
      };
    if (topic === "space:a")
      return {
        get value() {
          return {
            tabs,
            tabMru: [current(), 3],
            activeTabId: current(),
            tabGroups: [{ tabs: [1, 2, 3], activeTabId: current(), layout }],
          };
        },
      };
    return {};
  });
  const view = render(() => (
    <App
      registry={{
        explorer: () => null,
        terminal: (p) => <textarea aria-label={`shell ${p.tab.id}`} />,
      }}
    />
  ));
  const lists = view.getAllByRole("tablist", { name: "Workspace tabs" });
  expect(lists.map((l) => within(l).getAllByRole("tab").length)).toEqual([
    2, 1,
  ]);
  const left = view.getByLabelText("shell 1");
  left.focus();
  fireEvent.click(within(lists[1]).getByRole("tab"));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "focusTab",
    tabId: 2,
  });
  const right = view.getAllByRole("button", { name: "New tab" })[1];
  fireEvent.click(right);
  fireEvent.click(await screen.findByRole("menuitem", { name: "Terminal" }));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "openInCard",
    tabId: 2,
    tab: expect.objectContaining({ kind: "terminal", cwd: "/right" }),
  });
  fireEvent.click(right);
  fireEvent.click(await screen.findByRole("menuitem", { name: "New file" }));
  expect(await screen.findByText("in /right")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  left.focus();
  focus(2);
  flush();
  expect(document.activeElement).not.toBe(left);
  fireEvent.click(view.getAllByRole("button", { name: "Maximize pane" })[1]);
  flush();
  expect(view.getAllByRole("tablist", { name: "Workspace tabs" })).toHaveLength(
    1,
  );
  focus(1);
  flush();
  focus(2);
  flush();
  expect(view.getAllByRole("tablist", { name: "Workspace tabs" })).toHaveLength(
    2,
  );
  expect(view.getByLabelText("shell 1")).toBe(left);
  fireEvent.click(view.getAllByRole("button", { name: "Split down" })[0]);
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "splitCard",
    tabId: 1,
    cwd: "/left",
    direction: "col",
  });
});

it.each([true, false])(
  "leaves four panes alone when asked for one more, private %s",
  async (secret) => {
    const [room, setRoom] = createSignal(false);
    const leaf = (id: number) => ({
      kind: "leaf",
      id,
      cwd: "/a",
      slotId: null,
    });
    const split = (children: unknown[]) => ({
      kind: "split",
      id: 90,
      dir: "row",
      ratios: children.map(() => 1 / children.length),
      children,
    });
    const shell = (id: number, tree: unknown) => ({
      id,
      kind: "terminal",
      title: "zsh",
      customTitle: null,
      cold: false,
      blocks: false,
      private: secret,
      tree,
      activeLeafId: id,
      cwd: "/a",
    });
    const space = () => {
      const ids = room() ? [1, 2, 3] : [1, 2, 3, 4];
      if (secret)
        return {
          tabs: [shell(1, split(ids.map(leaf)))],
          tabMru: [1],
          activeTabId: 1,
        };
      const layout = split(
        ids.map((id) => ({ kind: "card", tabs: [id], activeTabId: id })),
      );
      return {
        tabs: ids.map((id) => shell(id, leaf(id))),
        tabMru: ids,
        activeTabId: 1,
        tabGroups: [{ tabs: ids, activeTabId: 1, layout }],
      };
    };
    vi.mocked(useTopic).mockImplementation(((topic: string) => {
      if (topic === "workspace")
        return {
          value: {
            activeId: "a",
            spaces: [
              { id: "a", name: "Desk", root: "/a", env: { kind: "local" } },
            ],
          },
        };
      if (topic === "space:a")
        return {
          get value() {
            return space();
          },
        };
      return {};
    }) as never);
    render(() => <App registry={{ terminal: () => null }} />);
    await Promise.resolve();
    const asked = () =>
      vi.mocked(commands.workspacePane).mock.calls.length +
      vi
        .mocked(commands.workspaceCommand)
        .mock.calls.filter(([command]) => command.kind === "splitCard").length;
    const press = () =>
      fireEvent.keyDown(
        window,
        IS_MAC
          ? { key: "d", metaKey: true }
          : { key: "D", ctrlKey: true, shiftKey: true },
      );
    press();
    expect(asked()).toBe(0);
    setRoom(true);
    flush();
    press();
    expect(asked()).toBe(1);
  },
);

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
  // Once for the Git panel, once for the folder on screen. Never again.
  await vi.waitFor(() => expect(commands.scmOpen).toHaveBeenCalledTimes(2));
  await vi.waitFor(() => expect(useTopic).toHaveBeenCalledWith("git:1"));
  const top = within(view.getByRole("tablist", { name: "Workspaces" }));
  const first = top.getByRole("tab", { name: "work · File 1" });
  const second = top.getByRole("tab", { name: "work · File 2" });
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
  expect(commands.scmOpen).toHaveBeenCalledTimes(2);
  expect(
    vi.mocked(useTopic).mock.calls.filter(([topic]) => topic === "git:1"),
  ).toHaveLength(2);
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

  const frame = () => {
    const iframe = ui.container.querySelector<HTMLIFrameElement>(
      'iframe[title="doc.pdf"]',
    );
    if (!iframe) throw new Error("Missing PDF preview iframe");
    return iframe;
  };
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
  expect(panel()?.style.visibility).toBe("hidden");

  select(3);
  flush();
  expect(frame()).toBe(initialFrame);
  expect(initialFrame.isConnected).toBe(true);
  expect(initialFrame.getAttribute("src")).toBe(
    "asset://localhost/work/doc.pdf",
  );
  expect(panel()?.getAttribute("data-active-panel")).toBe("true");
  expect(panel()?.hasAttribute("inert")).toBe(false);
  expect(panel()?.style.visibility).toBe("");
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
  expect(trigger.closest("[data-terminal-stack], .terax-pane")).toBeNull();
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

it("asks for a model inside the chat, once it knows there is none", async () => {
  const { ui, finish } = renderWithPendingProviderCheck();
  const ask = await ui.findByRole("button", { name: /Ask Terax/ });
  fireEvent.click(ask);
  await vi.dynamicImportSettled();
  flush();
  expect(ask.getAttribute("aria-expanded")).toBe("true");
  expect(screen.queryByRole("button", { name: "Choose a model" })).toBeNull();
  finish();
  fireEvent.click(
    await screen.findByRole("button", { name: "Choose a model" }),
  );
  expect(commands.openSettingsWindow).toHaveBeenCalledExactlyOnceWith("models");
  fireEvent.click(ask);
  flush();
  expect(ask.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("button", { name: "Choose a model" })).toBeNull();
});

it.each(["editor", "terminal", "git-history"] as const)(
  "returns the keyboard to the %s when the chat closes, without opening find",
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
          chat: () => <textarea aria-label="Message" />,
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
    const ask = ui.getByRole("button", { name: /Ask Terax/ });
    fireEvent.click(ask);
    flush();
    expect(focus).not.toHaveBeenCalled();
    fireEvent.click(ask);
    flush();
    expect(focus).toHaveBeenCalledTimes(kind === "git-history" ? 0 : 1);
    expect(openSearch).not.toHaveBeenCalled();
  },
);

it("shows an update once there is one, and nothing before", async () => {
  const [status, setStatus] = createSignal<UpdaterStatus_Serialize>({
    kind: "checking",
  });
  vi.mocked(useTopic).mockImplementation((name) => ({
    get value() {
      return (name === "updater" ? { status: status() } : undefined) as never;
    },
  }));
  render(() => <App registry={{ explorer: () => null }} />);
  flush();
  await vi.dynamicImportSettled();
  expect(screen.queryByRole("dialog")).toBeNull();
  setStatus({ kind: "available", update: { version: "9.9.9", body: "" } });
  flush();
  expect(
    await screen.findByRole("dialog", { name: "Terax v9.9.9 is available" }),
  ).toBeDefined();
});

it("offers to set up the agents until that is answered, and again when asked", async () => {
  const [seen, setSeen] = createSignal<Welcome>();
  vi.mocked(useTopic).mockImplementation((name) => ({
    get value() {
      return (
        name === "settings" ? { welcome: seen(), lspActivation: {} } : undefined
      ) as never;
    },
  }));
  vi.mocked(commands.settingsUpdate).mockImplementation(async (change) => {
    setSeen(change.welcome);
    return 1;
  });
  render(() => <App registry={{ explorer: () => null }} />);
  const dialog = () => screen.queryByRole("dialog", { name: "Set up agents" });
  await vi.dynamicImportSettled();
  flush();
  expect(dialog()).toBeNull();
  for (let time = 0; time < 2; time++) {
    setSeen("agents");
    flush();
    // The dialog is loaded when it is first shown.
    await vi.waitFor(() => expect(dialog()).toBeTruthy(), 5000);
    fireEvent.click(screen.getByRole("button", { name: "Later" }));
    await vi.waitFor(() => expect(seen()).toBe("seen"));
    flush();
    expect(dialog()).toBeNull();
  }
});

it("closes the active split pane once when the menu asks for it", async () => {
  const stop = vi.fn<() => void>();
  const handlers = new Map<string, () => void>();
  vi.mocked(listen).mockImplementation(async (name, handler) => {
    handlers.set(name, handler as unknown as () => void);
    return name === "terax:close-tab" ? stop : () => {};
  });
  const leaf = (id: number) => ({
    kind: "leaf",
    id,
    cwd: "/work",
    slotId: null,
  });
  vi.mocked(useTopic).mockImplementation(((name: string) => {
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
        value: {
          activeTabId: 1,
          tabMru: [1],
          tabs: [
            {
              id: 1,
              kind: "terminal",
              title: "Shell",
              activeLeafId: 3,
              cold: false,
              tree: {
                kind: "split",
                id: 9,
                dir: "row",
                children: [leaf(2), leaf(3)],
              },
            },
          ],
        },
      };
    return {};
  }) as unknown as typeof useTopic);
  const view = render(() => <App registry={{ terminal: () => null }} />);
  const close = handlers.get("terax:close-tab");
  close?.();
  expect(requestClose).toHaveBeenCalledExactlyOnceWith({
    kind: "leaf",
    leafId: 3,
  });
  pendingClose.mockReturnValue({} as ClosePlan);
  close?.();
  expect(requestClose).toHaveBeenCalledOnce();
  pendingClose.mockReturnValue(null);
  view.unmount();
  await vi.waitFor(() => expect(stop).toHaveBeenCalledOnce());
  vi.mocked(listen).mockImplementation(async () => () => {});
});
