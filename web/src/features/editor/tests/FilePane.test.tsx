import { commands, type Tab } from "@/core/commands";
import { commands as editorCommands } from "@/core/editorBindings";
import { FilePane } from "@/features/editor/FilePane";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  events: new Map<string, (event: { payload: unknown }) => void>(),
  unlisten: vi.fn(),
  version: { hash: "initial", size: 8 },
}));

vi.mock("@/core/editorBindings", () => ({
  commands: {
    fsSaveFileAs: vi.fn().mockResolvedValue(null),
    fsReadEditorFile: vi.fn().mockResolvedValue({
      file: { kind: "text", content: "on disk\n", mtime: 1, size: 8 },
      version: native.version,
    }),
    fsSaveEditorFile: vi.fn().mockResolvedValue({
      kind: "saved",
      mtime: 2,
      version: { hash: "updated", size: 9 },
    }),
  },
}));
vi.mock("@/core/commands", () => ({
  commands: {
    workspaceCommand: vi.fn().mockResolvedValue(null),
    fsWatchAdd: vi.fn().mockResolvedValue(null),
    fsWatchRemove: vi.fn().mockResolvedValue(null),
  },
}));
vi.mock("@/core/state", () => ({ useTopic: () => ({}) }));
vi.mock("@/features/editor/editorPreferences", () => ({
  useEditorPreferences: () => () => ({}),
}));
vi.mock("@/features/lsp/editorLsp", () => ({
  createEditorLsp: () => ({ extension: () => null, saved() {} }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen: async (
      label: string,
      callback: (event: { payload: unknown }) => void,
    ) => {
      native.events.set(label, callback);
      return native.unlisten;
    },
  }),
}));
vi.mock("@/features/editor/CodeEditor", () => ({
  SYNTAX_MAX_BYTES: Infinity,
  CodeEditor: (props: { content: string; onChange(value: string): void }) => (
    <textarea
      aria-label="File editor"
      value={props.content}
      onInput={(event) => props.onChange(event.currentTarget.value)}
    />
  ),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  native.events.clear();
});

const tab: Extract<Tab, { kind: "editor" }> = {
  kind: "editor",
  id: 11,
  title: "sample.txt",
  path: "/root/sample.txt",
  cold: false,
  dirty: false,
  preview: false,
  overrideLanguage: null,
};

it("publishes dirty state, blocks overwriting a reviewed write, and saves after explicit confirmation", async () => {
  let capabilities: PaneCapabilities["editor"] | undefined;
  const env = { kind: "local" } as const;
  const { findByRole, getByRole } = render(() => (
    <FilePane
      kind="editor"
      tab={tab}
      visible
      workspace={env}
      registerCapabilities={(next) => {
        capabilities = next;
        return () => {};
      }}
    />
  ));
  const editor = (await findByRole("textbox", {
    name: "File editor",
  })) as HTMLTextAreaElement;
  expect(editor.value).toBe("on disk\n");

  await vi.waitFor(() =>
    expect(commands.fsWatchAdd).toHaveBeenCalledWith(
      ["/root"],
      [tab.path],
      env,
    ),
  );
  fireEvent.input(editor, { target: { value: "my draft\n" } });
  flush();
  await vi.waitFor(() =>
    expect(commands.workspaceCommand).toHaveBeenCalledWith({
      kind: "setEditorDirty",
      tabId: tab.id,
      dirty: true,
    }),
  );

  vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
    file: { kind: "text", content: "applied review\n", size: 15, mtime: 2 },
    version: { hash: "reviewed", size: 15 },
  });
  native.events.get("fs:file-written")?.({
    payload: { path: tab.path, source: "ai" },
  });
  await findByRole("status");
  await capabilities?.save?.();
  expect(editor.value).toBe("my draft\n");
  expect(editorCommands.fsSaveEditorFile).not.toHaveBeenCalled();

  fireEvent.click(getByRole("button", { name: "Overwrite" }));
  await vi.waitFor(() =>
    expect(editorCommands.fsSaveEditorFile).toHaveBeenCalledWith(
      tab.path,
      "my draft\n",
      null,
      env,
    ),
  );
  await vi.waitFor(() =>
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
      kind: "setEditorDirty",
      tabId: tab.id,
      dirty: false,
    }),
  );
});

it("moves a dirty buffer and filesystem observers with a retargeted tab", async () => {
  const [currentTab, setTab] = createSignal(tab);
  let capabilities: PaneCapabilities["editor"] | undefined;
  const env = { kind: "local" } as const;
  const { findByRole, getByRole } = render(() => (
    <FilePane
      kind="editor"
      tab={currentTab()}
      visible
      workspace={env}
      registerCapabilities={(next) => {
        capabilities = next;
        return () => {};
      }}
    />
  ));
  const editor = await findByRole("textbox", { name: "File editor" });
  fireEvent.input(editor, { target: { value: "my draft\n" } });
  await vi.waitFor(() =>
    expect(commands.fsWatchAdd).toHaveBeenCalledWith(
      ["/root"],
      [tab.path],
      env,
    ),
  );
  await vi.waitFor(() =>
    expect(commands.workspaceCommand).toHaveBeenCalledWith({
      kind: "setEditorDirty",
      tabId: tab.id,
      dirty: true,
    }),
  );
  const newPath = "/root/renamed.txt";
  setTab({ ...tab, path: newPath, dirty: true, title: "renamed.txt" });
  flush();
  await vi.waitFor(() =>
    expect(commands.fsWatchRemove).toHaveBeenCalledWith(
      ["/root"],
      [tab.path],
      env,
    ),
  );
  await vi.waitFor(() =>
    expect(commands.fsWatchAdd).toHaveBeenCalledWith(["/root"], [newPath], env),
  );
  expect(
    (getByRole("textbox", { name: "File editor" }) as HTMLTextAreaElement)
      .value,
  ).toBe("my draft\n");
  await capabilities?.save?.();
  expect(editorCommands.fsSaveEditorFile).toHaveBeenCalledExactlyOnceWith(
    newPath,
    "my draft\n",
    native.version,
    env,
  );
});

it("saves a draft copy under the workspace root and can retry opening it", async () => {
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
  let capabilities: PaneCapabilities["editor"] | undefined;
  const open = vi.fn(async () => {}).mockRejectedValueOnce("Open failed");
  const env = { kind: "local" } as const;
  const { findByRole, findByText, getByRole } = render(() => (
    <FilePane
      kind="editor"
      tab={tab}
      visible
      workspace={env}
      workspaceRoot="/root"
      onOpenFile={open}
      registerCapabilities={(next) => {
        capabilities = next;
        return () => {};
      }}
    />
  ));
  const editor = await findByRole("textbox", { name: "File editor" });
  fireEvent.input(editor, { target: { value: "my draft\n" } });
  capabilities?.saveAs?.();
  flush();
  const input = getByRole("textbox", {
    name: "Filename relative to the workspace root",
  });
  const form = input.closest("form");
  if (!form) throw new Error("Save As form was not rendered");
  fireEvent.input(input, { target: { value: "../copy.txt" } });
  fireEvent.submit(form);
  await findByText("Enter a file path relative to the workspace root.");
  expect(editorCommands.fsSaveFileAs).not.toHaveBeenCalled();

  fireEvent.input(input, { target: { value: "copy.txt" } });
  fireEvent.submit(form);
  await findByText("Open failed");
  fireEvent.submit(form);
  await vi.waitFor(() => expect(open).toHaveBeenCalledTimes(2));
  expect(open).toHaveBeenLastCalledWith("/root/copy.txt");
  expect(editorCommands.fsSaveFileAs).toHaveBeenCalledExactlyOnceWith(
    "/root/copy.txt",
    "/root",
    "my draft\n",
    env,
  );
  expect(editorCommands.fsSaveEditorFile).not.toHaveBeenCalled();
});
