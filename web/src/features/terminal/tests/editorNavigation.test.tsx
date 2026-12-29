import { commands, type Tab } from "@/core/commands";
import {
  PaneContent,
  type PaneContentRegistry,
} from "@/features/panes/PaneContent";
import { createPaneRuntime } from "@/features/panes/paneRuntime";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush, onSettled, Show } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { openTerminalLink } from "../openTerminalLink";

vi.mock("@/core/commands", () => ({
  commands: {
    fsStat: vi.fn().mockResolvedValue({ kind: "file" }),
    fsCanonicalize: vi.fn().mockResolvedValue("/workspace/main.rs"),
    workspaceCommand: vi.fn(),
  },
}));

const editor: Extract<Tab, { kind: "editor" }> = {
  kind: "editor",
  id: 5,
  title: "main.rs",
  cold: false,
  path: "/workspace/main.rs",
  dirty: false,
  preview: false,
  overrideLanguage: null,
};
const terminal: Extract<Tab, { kind: "terminal" }> = {
  kind: "terminal",
  id: 1,
  title: "Shell",
  cold: false,
  cwd: "/workspace",
  activeLeafId: 2,
  tree: { kind: "leaf", id: 2, cwd: null, slotId: null },
  blocks: false,
  private: false,
  customTitle: null,
};

function mount() {
  const [active, setActive] = createSignal<Tab>(terminal);
  const [space, setSpace] = createSignal("work");
  const [mounted, setMounted] = createSignal(false);
  const jumpTo = vi.fn();
  const registry: PaneContentRegistry = {
    editor(props) {
      onSettled(() => props.registerCapabilities({ jumpTo }));
      return <div>Registered editor</div>;
    },
  };
  let runtime!: ReturnType<typeof createPaneRuntime>;
  function Shell() {
    runtime = createPaneRuntime(active, space);
    return (
      <Show when={mounted()}>
        <PaneContent
          content={{
            kind: "editor",
            tab: editor,
            visible: active().id === editor.id,
          }}
          registry={registry}
          runtime={runtime}
        />
      </Show>
    );
  }
  const ui = render(() => <Shell />);
  async function click(line: number, column: number) {
    const request = runtime.beginEditorNavigation("work");
    await openTerminalLink(
      {
        kind: "path",
        uri: "",
        text: `./main.rs:${line}:${column}`,
        segments: [],
        path: "./main.rs",
        line,
        column,
      },
      { cwd: "/workspace", focus() {}, isCurrent: request.isCurrent },
      "work",
      { kind: "local" },
      request.open,
    );
    flush();
  }
  return { ui, setActive, setSpace, setMounted, jumpTo, click };
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("keeps a terminal link position when the workspace returns a Windows path alias", async () => {
  const view = mount();
  vi.mocked(commands.fsCanonicalize).mockResolvedValueOnce(
    "d:/project/main.rs",
  );
  vi.mocked(commands.workspaceCommand).mockResolvedValueOnce(editor.id);
  await view.click(17, 7);
  view.setActive({ ...editor, path: "D:\\project\\main.rs" });
  view.setMounted(true);
  flush();
  expect(view.jumpTo).toHaveBeenCalledExactlyOnceWith(17, 7);
});

it("delivers the exact link location when the opened editor mounts, and when an existing editor is activated", async () => {
  const view = mount();
  let finishOpen!: (tabId: number) => void;
  vi.mocked(commands.workspaceCommand)
    .mockResolvedValueOnce(editor.id)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishOpen = resolve;
        }),
    );

  await view.click(12, 34);
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "openTab",
    spaceId: "work",
    tab: { kind: "editor", path: "/workspace/main.rs", pin: true },
    activate: true,
  });
  view.setActive(editor);
  flush();
  expect(view.jumpTo).not.toHaveBeenCalled();
  view.setMounted(true);
  flush();
  expect(view.ui.getByText("Registered editor")).toBeTruthy();
  expect(view.jumpTo).toHaveBeenCalledExactlyOnceWith(12, 34);

  view.setActive(terminal);
  flush();
  await view.click(56, 7);
  view.setActive(editor);
  flush();
  expect(view.jumpTo).toHaveBeenCalledOnce();
  finishOpen(editor.id);
  await vi.waitFor(() => {
    flush();
    expect(view.jumpTo).toHaveBeenLastCalledWith(56, 7);
  });
  expect(view.jumpTo).toHaveBeenCalledTimes(2);
});

it("discards clicks superseded by a newer request, tab change, or space change", async () => {
  const view = mount();
  let resolveOld!: (tabId: number) => void;
  vi.mocked(commands.workspaceCommand)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveOld = resolve;
        }),
    )
    .mockResolvedValue(editor.id);

  await view.click(10, 2);
  await view.click(20, 3);
  resolveOld(editor.id);
  view.setActive(editor);
  view.setMounted(true);
  flush();
  expect(view.jumpTo).toHaveBeenCalledExactlyOnceWith(20, 3);

  view.setActive(terminal);
  flush();
  await view.click(30, 4);
  view.setActive({ ...terminal, id: 10 });
  flush();
  view.setActive(editor);
  flush();
  expect(view.jumpTo).toHaveBeenCalledOnce();

  view.setActive(terminal);
  flush();
  await view.click(40, 5);
  view.setSpace("different");
  view.setActive(editor);
  flush();
  view.setSpace("work");
  flush();
  expect(view.jumpTo).toHaveBeenCalledOnce();
});
