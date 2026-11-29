import { App } from "@/app/App";
import { commands } from "@/core/commands";
import { useTopic } from "@/core/state";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { homeDir } from "@tauri-apps/api/path";
import { createSignal, flush, onSettled } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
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
vi.mock("@/app/windowLifecycle", () => ({
  createWindowLifecycle: () => ({
    close: { pending: () => null, request: vi.fn() },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    workspaceCommand: vi.fn(async () => null),
    paletteQuery: vi.fn(),
    paletteRecordUse: vi.fn(async () => null),
    scmOpen: vi.fn(async () => ({ summaryTopic: "git:1", repoRoot: "/work" })),
    ptyShellName: vi.fn(async () => "sh"),
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

it("renders Rust selection, commits the keyboard switcher on modifier release, and keeps repository demand stable across snapshots", async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
      unobserve() {}
    },
  );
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
  const view = render(() => <App />);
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

it("routes real palette selections to the focused terminal and registered explorer", async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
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
  try {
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
    fireEvent.click(trigger);
    const input = await view.findByRole("combobox");
    fireEvent.input(input, { target: { value: ">git" } });
    await view.findByRole("option", { name: "git status" });
    fireEvent.keyDown(input, { key: "Enter" });
    await vi.waitFor(() =>
      expect(insert).toHaveBeenCalledExactlyOnceWith(3, "git status"),
    );
    fireEvent.click(trigger);
    const search = await view.findByRole("option", {
      name: /Search files by name/,
    });
    fireEvent.click(search);
    await vi.waitFor(() => expect(focusSearch).toHaveBeenCalledOnce());
    expect(commands.paletteRecordUse).toHaveBeenCalledExactlyOnceWith(
      "explorer.search",
    );
  } finally {
    Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
    Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  }
});
