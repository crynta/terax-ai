import { App } from "@/app/App";
import { commands } from "@/core/commands";
import { useTopic } from "@/core/state";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { homeDir } from "@tauri-apps/api/path";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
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
vi.mock("@/app/windowLifecycle", () => ({
  createWindowLifecycle: () => ({
    close: { pending: () => null, request: vi.fn() },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    workspaceCommand: vi.fn(async () => null),
    scmGetTarget: vi.fn(async () => null),
    scmPlanContext: vi.fn(async () => ({
      live: true,
      summaryPath: "/work",
      graphPath: "/work",
    })),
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
  const view = render(() => (
    <App registry={{ explorer: () => <div>Files</div> }} />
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
