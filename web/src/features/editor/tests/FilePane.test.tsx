import { commands, type Tab } from "@/core/commands";
import { commands as editorCommands } from "@/core/editorBindings";
import { notifyRepositoryChanged, requestFileRefresh } from "@/core/gitChanges";
import { FilePane } from "@/features/editor/FilePane";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { search } from "@codemirror/search";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createEffect, createSignal, flush, onSettled } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  view: undefined as EditorView | undefined,
  events: new Map<string, (event: { payload: unknown }) => void>(),
  unlisten: vi.fn(),
  version: { hash: "initial", size: 8 },
  settings: {} as { value?: unknown },
  windows: false,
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
    assetGrant: vi.fn().mockResolvedValue("grant"),
    assetRevoke: vi.fn().mockResolvedValue(null),
    fsCanonicalize: vi.fn((path: string) => Promise.resolve(path)),
    shellRunCommand: vi
      .fn()
      .mockResolvedValue({ timed_out: false, exit_code: 0 }),
    fsWatchAdd: vi.fn().mockResolvedValue(null),
    fsWatchRemove: vi.fn().mockResolvedValue(null),
  },
}));
vi.mock("@/core/state", () => ({ useTopic: () => native.settings }));
vi.mock("@/core/platform", async (original) => ({
  ...(await original<typeof import("@/core/platform")>()),
  get IS_WINDOWS() {
    return native.windows;
  },
}));
vi.mock("@/features/editor/editorPreferences", () => ({
  useEditorPreferences: () => () => ({}),
}));
vi.mock("@/features/lsp/editorLsp", () => ({
  createEditorLsp: () => ({ extension: () => null, saved() {} }),
}));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://localhost${path}`,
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
  CodeEditor: (props: {
    content: string;
    onChange(value: string): void;
    onViewChange(view: EditorView | null): void;
  }) => {
    const [value, setValue] = createSignal("");
    createEffect(
      () => props.content,
      (content) => {
        setValue(content);
      },
    );
    onSettled(() => {
      if (native.view) props.onViewChange(native.view);
      return () => props.onViewChange(null);
    });
    return (
      <textarea
        aria-label="File editor"
        value={value()}
        onInput={(event) => {
          const content = event.currentTarget.value;
          setValue(content);
          props.onChange(content);
        }}
      />
    );
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  native.events.clear();
  native.view = undefined;
  native.settings.value = undefined;
  native.windows = false;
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

  fireEvent.click(getByRole("button", { name: "Save my version" }));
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

it("refreshes only discarded files even if native watching failed", async () => {
  native.windows = true;
  vi.mocked(commands.fsWatchAdd).mockRejectedValueOnce("watch unavailable");
  const path = "C:\\repo\\src\\file.ts";
  const ui = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      workspace={{ kind: "local" }}
      registerCapabilities={() => () => {}}
    />
  ));
  const editor = await ui.findByRole<HTMLTextAreaElement>("textbox");
  const read = vi.mocked(editorCommands.fsReadEditorFile);
  notifyRepositoryChanged("C:/repo", null);
  requestFileRefresh("C:/other", null, ["src/file.ts"]);
  requestFileRefresh("C:/repo", null, ["src/other.ts"]);
  requestFileRefresh("C:/repo", { kind: "wsl", distro: "Debian" }, [
    "src/file.ts",
  ]);
  expect(read).toHaveBeenCalledOnce();

  read.mockResolvedValueOnce({
    file: { kind: "text", content: "restored\n", mtime: 2, size: 9 },
    version: { hash: "restored", size: 9 },
  });
  requestFileRefresh("C:/repo/", null, ["src/file.ts", "src/other.ts"]);
  await vi.waitFor(() => {
    flush();
    expect(editor.value).toBe("restored\n");
  });
  ui.unmount();
  requestFileRefresh("C:/repo", null, ["src/file.ts"]);
  expect(read).toHaveBeenCalledTimes(2);
});

it("keeps the draft of a removed file inside a collapsed untracked directory", async () => {
  vi.mocked(commands.fsWatchAdd).mockRejectedValueOnce("watch unavailable");
  vi.mocked(commands.fsCanonicalize).mockResolvedValueOnce(
    "/repo/generated/deep/file.ts",
  );
  const ui = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path: "/link/deep/file.ts" }}
      visible
      registerCapabilities={() => () => {}}
    />
  ));
  const editor = await ui.findByRole<HTMLTextAreaElement>("textbox");
  fireEvent.input(editor, { target: { value: "my draft" } });
  flush();
  const read = vi.mocked(editorCommands.fsReadEditorFile);
  requestFileRefresh("/repo", null, ["gen/", "generated-more/", "generated"]);
  expect(read).toHaveBeenCalledOnce();
  read.withImplementation(
    async () => {
      throw new Error("file removed");
    },
    () => requestFileRefresh("/repo", null, ["generated/"]),
  );
  expect(read).toHaveBeenCalledTimes(2);
  await ui.findByText("This file can no longer be read from disk");
  expect(editor.value).toBe("my draft");
  expect(editorCommands.fsSaveEditorFile).not.toHaveBeenCalled();
});

it("keeps a WSL draft on discard and only accepts a matching distro and path", async () => {
  native.windows = true;
  vi.mocked(commands.fsWatchAdd).mockRejectedValueOnce("watch unavailable");
  const env = { kind: "wsl", distro: "Debian" } as const;
  const ui = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path: "/repo/src/file.ts" }}
      visible
      workspace={env}
      registerCapabilities={() => () => {}}
    />
  ));
  const editor = await ui.findByRole<HTMLTextAreaElement>("textbox");
  fireEvent.input(editor, { target: { value: "my draft\n" } });
  flush();
  const read = vi.mocked(editorCommands.fsReadEditorFile);
  requestFileRefresh("/repo", null, ["src/file.ts"]);
  requestFileRefresh("/repo", { kind: "wsl", distro: "Ubuntu" }, [
    "src/file.ts",
  ]);
  requestFileRefresh("/repo", env, ["src\\file.ts", "src/FILE.ts"]);
  expect(read).toHaveBeenCalledOnce();

  read.mockResolvedValueOnce({
    file: { kind: "text", content: "restored\n", mtime: 2, size: 9 },
    version: { hash: "restored", size: 9 },
  });
  requestFileRefresh("/repo", env, ["src/file.ts", "untracked.txt"]);
  await ui.findByText("This file changed on disk");
  expect(editor.value).toBe("my draft\n");
  expect(editorCommands.fsSaveEditorFile).not.toHaveBeenCalled();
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

it("keeps a draft for equivalent workspace snapshots and resets it for another distro", async () => {
  const env = { kind: "wsl" as const, distro: "Debian" };
  const [workspace, setWorkspace] = createSignal(env);
  const ui = render(() => (
    <FilePane
      kind="editor"
      tab={tab}
      visible
      workspace={workspace()}
      registerCapabilities={() => () => {}}
    />
  ));
  const editor = await ui.findByRole("textbox", { name: "File editor" });
  fireEvent.input(editor, { target: { value: "my draft\n" } });
  setWorkspace({ ...env });
  flush();
  expect(ui.getByDisplayValue("my draft")).toBe(editor);
  expect(commands.fsWatchAdd).toHaveBeenCalledOnce();
  expect(commands.fsWatchRemove).not.toHaveBeenCalledWith(
    ["/root"],
    [tab.path],
    env,
  );

  const next = { kind: "wsl", distro: "Ubuntu" } as const;
  setWorkspace(next);
  flush();
  expect(await ui.findByDisplayValue("on disk")).toBeTruthy();
  expect(commands.fsWatchAdd).toHaveBeenLastCalledWith(
    ["/root"],
    [tab.path],
    next,
  );
  await vi.waitFor(() =>
    expect(commands.fsWatchRemove).toHaveBeenCalledWith(
      ["/root"],
      [tab.path],
      env,
    ),
  );
});

it("saves a draft copy under the workspace root and can retry opening it", async () => {
  let capabilities: PaneCapabilities["editor"] | undefined;
  const open = vi.fn(async () => {}).mockRejectedValueOnce("Open failed");
  const env = { kind: "local" } as const;
  const { findByRole } = render(() => (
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
  await vi.waitFor(() => expect(capabilities?.saveAs).toBeDefined());
  capabilities?.saveAs?.();
  flush();
  await vi.dynamicImportSettled();
  flush();
  const input = await screen.findByRole("textbox", {
    name: /^Name in /,
  });
  const form = input.closest("form");
  if (!form) throw new Error("Save As form was not rendered");
  fireEvent.input(input, { target: { value: "../copy.txt" } });
  fireEvent.submit(form);
  await screen.findByText("Enter a name inside this folder");
  expect(editorCommands.fsSaveFileAs).not.toHaveBeenCalled();

  fireEvent.input(input, { target: { value: "copy.txt" } });
  fireEvent.submit(form);
  await screen.findByText("Open failed");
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

it("binds a PDF preview to the version the editor read", async () => {
  const path = "/root/report.pdf";
  const version = { hash: "first", size: 42 };
  vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
    file: { kind: "binary", size: version.size },
    version,
  });
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      registerCapabilities={() => () => {}}
    />
  ));
  expect(await view.findByTitle("report.pdf")).toBeTruthy();
  expect(commands.assetGrant).toHaveBeenCalledExactlyOnceWith(
    path,
    null,
    version,
  );
});

it("reads the current PDF version on retry when no watch is available", async () => {
  const path = "/root/report.pdf";
  const first = { hash: "first", size: 42 };
  const replacement = { hash: "replacement", size: 42 };
  vi.mocked(commands.fsWatchAdd).mockRejectedValueOnce("watch unavailable");
  for (const version of [first, replacement]) {
    vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
      file: { kind: "binary", size: version.size },
      version,
    });
  }
  vi.mocked(commands.assetGrant)
    .mockRejectedValueOnce("PDF changed since it was opened")
    .mockImplementationOnce(async (_path, _workspace, version) => {
      if (version?.hash !== replacement.hash) throw new Error("Old version");
      return "new-grant";
    });
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      registerCapabilities={() => () => {}}
    />
  ));
  fireEvent.click(await view.findByRole("button", { name: "Retry" }));
  await vi.waitFor(() =>
    expect(commands.assetGrant).toHaveBeenLastCalledWith(
      path,
      null,
      replacement,
    ),
  );
  expect((await view.findByTitle("report.pdf")).getAttribute("src")).toContain(
    "token=new-grant",
  );
});

it("adopts a PDF saved by another writer when it matches the draft", async () => {
  const path = "/root/report.pdf";
  const content = "%PDF-1.7\n1 0 obj << >> endobj\n%%EOF\n";
  const version = { hash: "external", size: content.length };
  let capabilities: PaneCapabilities["editor"] | undefined;
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      registerCapabilities={(next) => {
        capabilities = next;
        return () => {};
      }}
    />
  ));
  const editor = await view.findByRole("textbox", { name: "File editor" });
  fireEvent.input(editor, { target: { value: content } });
  await vi.waitFor(() =>
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
      kind: "setEditorDirty",
      tabId: tab.id,
      dirty: true,
    }),
  );
  vi.mocked(editorCommands.fsReadEditorFile).mockImplementationOnce(
    async (_path, _env, _force, preserveText) => ({
      file: preserveText
        ? { kind: "text", content, size: version.size, mtime: 2 }
        : { kind: "binary", size: version.size },
      version,
    }),
  );
  native.events.get("fs:file-written")?.({ payload: { path } });
  await vi.waitFor(() =>
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
      kind: "setEditorDirty",
      tabId: tab.id,
      dirty: false,
    }),
  );
  expect(commands.assetGrant).not.toHaveBeenCalled();
  expect(editorCommands.fsSaveEditorFile).not.toHaveBeenCalled();
  fireEvent.input(editor, { target: { value: "next edit" } });
  await capabilities?.save?.();
  expect(editorCommands.fsSaveEditorFile).toHaveBeenCalledExactlyOnceWith(
    path,
    "next edit",
    version,
    null,
  );
});

it("registers both listeners and awaits the watch before reading a media file", async () => {
  let completeWatch!: () => void;
  vi.mocked(commands.fsWatchAdd).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        completeWatch = () => resolve(null);
      }),
  );
  const path = "/root/sample.png";
  vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
    file: { kind: "binary", size: 128 },
    version: null,
  });
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      registerCapabilities={() => () => {}}
    />
  ));

  await vi.waitFor(() => expect(commands.fsWatchAdd).toHaveBeenCalledOnce());
  expect(native.events.has("fs:file-written")).toBe(true);
  expect(native.events.has("fs:changed")).toBe(true);
  native.events.get("fs:changed")?.({ payload: { paths: [path] } });
  expect(editorCommands.fsReadEditorFile).not.toHaveBeenCalled();
  completeWatch();

  expect(await view.findByRole("img")).toBeTruthy();
  expect(editorCommands.fsReadEditorFile).toHaveBeenCalledExactlyOnceWith(
    path,
    null,
    false,
    false,
  );
  expect(commands.assetGrant).toHaveBeenCalledExactlyOnceWith(path, null, null);
  view.unmount();
  expect(commands.assetRevoke).toHaveBeenCalledExactlyOnceWith("grant");
});

it("releases the asset grant if a watched file becomes text", async () => {
  const path = "/root/sample.svg";
  vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
    file: { kind: "toolarge", size: 9000000, limit: 5000000 },
    version: null,
  });
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      registerCapabilities={() => () => {}}
    />
  ));

  expect(await view.findByRole("img")).toBeTruthy();
  native.events.get("fs:changed")?.({ payload: { paths: ["/tmp/other.svg"] } });
  expect(editorCommands.fsReadEditorFile).toHaveBeenCalledOnce();

  native.events.get("fs:changed")?.({ payload: { paths: [path] } });
  expect(
    await view.findByRole("textbox", { name: "File editor" }),
  ).toBeTruthy();
  expect(editorCommands.fsReadEditorFile).toHaveBeenCalledTimes(2);
  expect(view.queryByRole("img")).toBeNull();
  expect(commands.assetRevoke).toHaveBeenCalledExactlyOnceWith("grant");
});

it("loads a fresh asset URL when a watched preview changes at the same path", async () => {
  const path = "/root/sample.png";
  vi.mocked(editorCommands.fsReadEditorFile)
    .mockResolvedValueOnce({
      file: { kind: "binary", size: 128 },
      version: null,
    })
    .mockResolvedValueOnce({
      file: { kind: "binary", size: 128 },
      version: null,
    });
  vi.mocked(commands.assetGrant)
    .mockResolvedValueOnce("first-grant")
    .mockResolvedValueOnce("fresh-grant");

  const [visible, setVisible] = createSignal(true);
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible={visible()}
      registerCapabilities={() => () => {}}
    />
  ));

  const initial = await view.findByRole("img");
  expect(initial.getAttribute("src")).toBe(
    "asset://localhost/root/sample.png?token=first-grant",
  );
  setVisible(false);
  flush();
  native.events.get("fs:file-written")?.({ payload: { path, source: "ai" } });
  await vi.waitFor(() => {
    expect(view.getByRole("img").getAttribute("src")).toBe(
      "asset://localhost/root/sample.png?token=fresh-grant",
    );
  });
  expect(view.getByRole("img")).not.toBe(initial);
  expect(commands.assetRevoke).toHaveBeenCalledExactlyOnceWith("first-grant");

  setVisible(true);
  flush();
  expect(commands.assetGrant).toHaveBeenCalledTimes(2);
  view.unmount();
  expect(commands.assetRevoke).toHaveBeenLastCalledWith("fresh-grant");
});

it("dispatches a queued line jump once a watched asset becomes a text editor", async () => {
  const path = "/root/sample.svg";
  vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
    file: { kind: "binary", size: 128 },
    version: null,
  });
  const dispatch = vi.fn();
  native.view = {
    dispatch,
    focus: vi.fn(),
    state: { doc: { lines: 3, line: () => ({ from: 40, length: 4 }) } },
  } as unknown as EditorView;
  let capabilities: PaneCapabilities["editor"] | undefined;
  const view = render(() => (
    <FilePane
      kind="editor"
      tab={{ ...tab, path }}
      visible
      registerCapabilities={(next) => {
        capabilities = next;
        return () => {};
      }}
    />
  ));
  expect(await view.findByRole("img")).toBeTruthy();
  expect(capabilities?.search).toBeUndefined();
  capabilities?.jumpTo?.(3, 2);
  expect(dispatch).not.toHaveBeenCalled();

  native.events.get("fs:changed")?.({ payload: { paths: [path] } });
  expect(
    await view.findByRole("textbox", { name: "File editor" }),
  ).toBeTruthy();
  expect(dispatch).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ selection: { anchor: 41 } }),
  );
  expect(capabilities?.search?.kind).toBe("editor");

  vi.mocked(editorCommands.fsReadEditorFile).mockResolvedValueOnce({
    file: { kind: "binary", size: 128 },
    version: null,
  });
  native.events.get("fs:changed")?.({ payload: { paths: [path] } });
  expect(await view.findByRole("img")).toBeTruthy();
  expect(capabilities?.search).toBeUndefined();
  expect(editorCommands.fsReadEditorFile).toHaveBeenCalledTimes(3);
  expect(commands.fsWatchAdd).toHaveBeenCalledOnce();
});

it("finds editor matches while typing and reads the full CodeMirror selection", async () => {
  const doc = "first hit\nsecond hit\nlast";
  const editor = new EditorView({
    state: EditorState.create({ doc, extensions: [search()] }),
  });
  native.view = editor;
  let capabilities: PaneCapabilities["editor"] | undefined;
  try {
    const view = render(() => (
      <FilePane
        kind="editor"
        tab={tab}
        visible
        registerCapabilities={(next) => {
          capabilities = next;
          return () => {};
        }}
      />
    ));
    await view.findByRole("textbox", { name: "File editor" });
    expect(capabilities?.selection?.()).toBeNull();
    capabilities?.search?.setQuery("hit");
    expect(editor.state.selection.main.from).toBe(doc.indexOf("hit"));
    capabilities?.search?.findNext?.("hit");
    expect(editor.state.selection.main.from).toBe(doc.lastIndexOf("hit"));
    editor.dispatch({ selection: { anchor: doc.length, head: 0 } });
    expect(capabilities?.selection?.()).toBe(doc);
  } finally {
    editor.destroy();
  }
});

it.each([
  {
    windows: false,
    workspace: { kind: "local" } as const,
    path: "/root/my\\file.txt",
    cwd: "/root",
  },
  {
    windows: true,
    workspace: { kind: "wsl", distro: "Debian" } as const,
    path: "/root/my\\file.txt",
    cwd: "/root",
  },
  {
    windows: true,
    workspace: { kind: "local" } as const,
    path: "C:\\root\\file.txt",
    cwd: "C:\\root",
  },
])(
  "uses the formatter cwd separators for $workspace.kind ($path)",
  async ({ windows, workspace, path, cwd }) => {
    native.windows = windows;
    native.settings.value = {
      editorFormatOnSave: true,
      editorFormatter: "custom",
      editorFormatterByLang: {},
      editorCustomFormatCommand: "fmt {file}",
    };
    let capabilities: PaneCapabilities["editor"] | undefined;
    const view = render(() => (
      <FilePane
        kind="editor"
        tab={{ ...tab, path }}
        workspace={workspace}
        visible
        registerCapabilities={(next) => {
          capabilities = next;
          return () => {};
        }}
      />
    ));
    const input = await view.findByRole("textbox", { name: "File editor" });
    fireEvent.input(input, { target: { value: "draft" } });
    await capabilities?.save?.();
    expect(commands.shellRunCommand).toHaveBeenCalledWith(
      expect.stringMatching(/^fmt /),
      cwd,
      20,
      workspace,
    );
  },
);
