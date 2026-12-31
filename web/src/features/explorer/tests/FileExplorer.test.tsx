import type { Meta, Node_Serialize } from "@/core/commands";
import { readTerminalClipboard } from "@/features/terminal/lib/terminalClipboard";
import { toast } from "@/ui/toast";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FileExplorer, type FileExplorerHandle } from "../FileExplorer";

const ipc = vi.hoisted(() => ({
  explorerOpen: vi.fn(),
  explorerSetExpanded: vi.fn(),
  explorerRefresh: vi.fn(),
  explorerSetPreferences: vi.fn(),
  explorerCreate: vi.fn(),
  explorerRename: vi.fn(),
  explorerPlanMove: vi.fn(),
  explorerMove: vi.fn(),
  explorerCopy: vi.fn(),
  explorerDelete: vi.fn(),
  explorerClipboardSet: vi.fn(),
  explorerPaste: vi.fn(),
  explorerRelativePath: vi.fn(),
  fsSearch: vi.fn(),
}));
const native = vi.hoisted(() => ({
  listen: vi.fn(),
  detach: vi.fn(),
  reveal: vi.fn(),
  readText: vi.fn(),
  writeText: vi.fn(),
  retainTopic: vi.fn(),
  releaseTopic: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: ipc }));
vi.mock("@/core/state", async () => {
  const { onCleanup } = await import("solid-js");
  return {
    useStateStreamToken: () => () => "session",
    useTopic(name: string) {
      native.retainTopic(name);
      onCleanup(() => native.releaseTopic(name));
      return {
        get value() {
          return name.endsWith(":meta") ? meta() : nodes();
        },
      };
    },
  };
});
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: native.listen }),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({
  readText: native.readText,
  writeText: native.writeText,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: native.reveal,
}));

const root = "/workspace";
const folder = `${root}/src`;
const file = `${root}/index.ts`;
const hidden = `${root}/.hidden`;
const empty: Node_Serialize = {
  entry: null,
  children: null,
  error: null,
  gitStatus: null,
};
function node(
  name: string,
  kind: "dir" | "file",
  data: Partial<Node_Serialize> = {},
): Node_Serialize {
  return {
    ...empty,
    entry: { name, kind, gitignored: false, size: 0, mtime: 0 },
    ...data,
  };
}

const [nodes, setNodes] = createSignal<Record<string, Node_Serialize>>({});
const [meta, setMeta] = createSignal<Meta>();
const preferences = { showHidden: false, gitDecorations: true };

type NativeDrop = (event: {
  payload: {
    type: "drop" | "over" | "leave";
    position: { x: number; y: number };
    paths?: string[];
  };
}) => void;
let drop: NativeDrop;

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(72);
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: vi.fn(),
  });
  ipc.explorerOpen.mockResolvedValue("root-id");
  ipc.explorerSetExpanded.mockResolvedValue(null);
  ipc.explorerRefresh.mockResolvedValue(null);
  ipc.explorerSetPreferences.mockResolvedValue(null);
  ipc.explorerCreate.mockResolvedValue(null);
  ipc.explorerRename.mockResolvedValue(null);
  ipc.explorerPlanMove.mockResolvedValue([]);
  ipc.explorerMove.mockResolvedValue({ status: "moved" });
  ipc.explorerCopy.mockResolvedValue({ created: [], failed: [] });
  ipc.explorerDelete.mockResolvedValue({ deleted: [], failed: 0 });
  ipc.explorerClipboardSet.mockResolvedValue(null);
  ipc.explorerPaste.mockResolvedValue({ created: [], failed: [] });
  ipc.fsSearch.mockResolvedValue({
    hits: [],
    cancelled: false,
    truncated: false,
  });
  native.listen.mockImplementation((callback: NativeDrop) => {
    drop = callback;
    return Promise.resolve(native.detach);
  });
  native.reveal.mockResolvedValue(undefined);
  native.readText.mockResolvedValue("old clipboard");
  native.writeText.mockResolvedValue(undefined);
  ipc.explorerRelativePath.mockResolvedValue("index.ts");
  setMeta({ root, expanded: [], preferences });
  setNodes({
    [root]: { ...empty, children: [folder, file] },
    [folder]: node("src", "dir"),
    [file]: node("index.ts", "file"),
  });
  flush();
});

afterEach(() => {
  cleanup();
  flush();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function mount(extra: Partial<Parameters<typeof FileExplorer>[0]> = {}) {
  const open = vi.fn();
  let handle: FileExplorerHandle | undefined;
  const view = render(() => (
    <FileExplorer
      rootPath={root}
      spaceId="space"
      preferences={preferences}
      onOpenFile={open}
      register={(next) => {
        handle = next;
      }}
      {...extra}
    />
  ));
  flush();
  return { ...view, open, handle: () => handle };
}

function expectKeysLeftToIme(input: HTMLElement, keys: string[]) {
  for (const composition of [{ isComposing: true }, { keyCode: 229 }]) {
    for (const key of keys) {
      expect(fireEvent.keyDown(input, { key, ...composition })).toBe(true);
    }
  }
  flush();
  expect(document.activeElement).toBe(input);
}

it("windows a native-order tree and navigates across non-mounted rows", async () => {
  const paths = Array.from(
    { length: 100 },
    (_, index) => `${root}/file-${index}.txt`,
  );
  setNodes({
    ...Object.fromEntries(
      paths.map((path, index) => [path, node(`file-${index}.txt`, "file")]),
    ),
    [root]: { ...empty, children: paths },
  });
  const view = mount();
  await view.findByRole("treeitem", { name: "file-0.txt" });
  expect(view.queryByRole("treeitem", { name: "file-90.txt" })).toBeNull();
  const tree = view.getByRole("tree");
  fireEvent.keyDown(tree, { key: "End" });
  flush();
  fireEvent.keyDown(tree, { key: "Enter" });
  expect(view.open).toHaveBeenCalledWith(paths[99]);
  const row = await view.findByRole("treeitem", { name: "file-99.txt" });
  expect(row.getAttribute("aria-selected")).toBe("true");
  fireEvent.keyDown(tree, { key: "ArrowUp" });
  flush();
  fireEvent.keyDown(tree, { key: "Enter" });
  expect(view.open).toHaveBeenLastCalledWith(paths[98]);
  expect(view.queryByRole("treeitem", { name: "file-0.txt" })).toBeNull();
});

it("expands from the topic, reveals a descendant, and uses typed create and rename commands", async () => {
  const nested = `${folder}/readme.md`;
  const renamed = `${folder}/guide.md`;
  ipc.explorerRename.mockResolvedValue(renamed);
  const onPathRenamed = vi.fn();
  const view = mount({ onPathRenamed });
  await view.findByRole("treeitem", { name: "src" });
  view.handle()?.reveal(nested);
  flush();
  expect(ipc.explorerSetExpanded).toHaveBeenCalledWith("root-id", folder, true);
  setMeta({ root, expanded: [folder], preferences });
  setNodes({
    ...nodes(),
    [folder]: node("src", "dir", { children: [nested] }),
    [nested]: node("readme.md", "file"),
  });
  flush();
  const nestedItem = view.getByRole("treeitem", { name: "readme.md" });
  expect(nestedItem.getAttribute("aria-selected")).toBe("true");
  fireEvent.keyDown(view.getByRole("tree"), { key: "F2" });
  flush();
  const rename = view.getByRole("textbox", { name: "Rename" });
  fireEvent.input(rename, { target: { value: "gui.md" } });
  expectKeysLeftToIme(rename, ["Enter", "Escape"]);
  expect(ipc.explorerRename).not.toHaveBeenCalled();
  fireEvent.input(rename, { target: { value: "guide.md" } });
  fireEvent.keyDown(rename, { key: "Enter" });
  flush();
  await waitFor(() =>
    expect(onPathRenamed).toHaveBeenCalledWith(nested, renamed, null),
  );
  expect(ipc.explorerRename).toHaveBeenCalledExactlyOnceWith(
    "root-id",
    nested,
    "guide.md",
  );

  fireEvent.click(view.getByRole("button", { name: "New file" }));
  flush();
  const create = view.getByRole("textbox", { name: "New file" });
  fireEvent.input(create, { target: { value: "new.txt" } });
  expectKeysLeftToIme(create, ["Enter", "Escape"]);
  expect(ipc.explorerCreate).not.toHaveBeenCalled();
  fireEvent.keyDown(create, { key: "Escape" });
  flush();
  expect(ipc.explorerCreate).not.toHaveBeenCalled();

  fireEvent.click(view.getByRole("button", { name: "New file" }));
  flush();
  const accepted = view.getByRole("textbox", { name: "New file" });
  fireEvent.input(accepted, { target: { value: "new.txt" } });
  fireEvent.keyDown(accepted, { key: "Enter" });
  flush();
  expect(ipc.explorerCreate).toHaveBeenCalledExactlyOnceWith(
    "root-id",
    root,
    "new.txt",
    false,
  );
});

it("retries a pending reveal when the native explorer root reopens", async () => {
  const [visible, setVisible] = createSignal(true);
  const view = mount({
    get visible() {
      return visible();
    },
  });
  await view.findByRole("treeitem", { name: "src" });
  view.handle()?.reveal(`${folder}/readme.md`);
  flush();
  expect(ipc.explorerSetExpanded).toHaveBeenCalledExactlyOnceWith(
    "root-id",
    folder,
    true,
  );

  setVisible(false);
  flush();
  ipc.explorerOpen.mockResolvedValueOnce("replacement-root");
  setVisible(true);
  flush();
  await waitFor(() =>
    expect(ipc.explorerSetExpanded).toHaveBeenLastCalledWith(
      "replacement-root",
      folder,
      true,
    ),
  );
});

it("reacts to Git decoration frames and releases native work while collapsed", async () => {
  const [visible, setVisible] = createSignal(true);
  const [showHidden, setShowHidden] = createSignal(false);
  const view = mount({
    get visible() {
      return visible();
    },
    get preferences() {
      return { showHidden: showHidden(), gitDecorations: true };
    },
  });
  await view.findByRole("treeitem", { name: "index.ts" });
  expect(
    view.getByText("index.ts").classList.contains("dark:text-amber-200/85"),
  ).toBe(false);
  setNodes({
    ...nodes(),
    [file]: node("index.ts", "file", { gitStatus: "M" }),
  });
  flush();
  expect(
    view.getByText("index.ts").classList.contains("dark:text-amber-200/85"),
  ).toBe(true);
  setShowHidden(true);
  flush();
  await waitFor(() =>
    expect(ipc.explorerSetPreferences).toHaveBeenCalledWith("root-id", {
      showHidden: true,
      gitDecorations: true,
    }),
  );
  setNodes({
    ...nodes(),
    [root]: { ...empty, children: [folder, hidden, file] },
    [hidden]: node(".hidden", "file"),
  });
  flush();
  expect(view.getByText(".hidden")).toBeTruthy();

  setVisible(false);
  flush();
  expect(native.releaseTopic).toHaveBeenCalledWith("explorer:root-id");
  expect(native.releaseTopic).toHaveBeenCalledWith("explorer:root-id:meta");
  expect(native.detach).toHaveBeenCalledTimes(1);
  expect(view.handle()).toBeUndefined();
  fireEvent.keyDown(view.getByRole("tree"), {
    key: "v",
    ctrlKey: true,
    metaKey: false,
  });
  expect(ipc.explorerPaste).not.toHaveBeenCalled();
  setVisible(true);
  flush();
  await view.findByRole("treeitem", { name: "index.ts" });
  expect(ipc.explorerOpen).toHaveBeenCalledTimes(2);
});

it("says that a folder is empty and retries one that could not be read", async () => {
  const view = mount();
  await view.findByRole("treeitem", { name: "index.ts" });
  setNodes({
    [root]: { ...empty, children: [folder] },
    [folder]: node("src", "dir", { error: "Permission denied (os error 13)" }),
  });
  setMeta({ root, expanded: [folder], preferences });
  flush();
  expect(view.getByText("Permission denied")).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "Retry" }));
  expect(ipc.explorerRefresh).toHaveBeenCalledWith("root-id", folder);

  setNodes({ [root]: { ...empty, children: [] } });
  flush();
  expect(view.getByText("No visible files")).toBeTruthy();
  setMeta({
    root,
    expanded: [],
    preferences: { ...preferences, showHidden: true },
  });
  flush();
  expect(view.getByText("Empty folder")).toBeTruthy();
});

it("shows a folder found by search in the tree", async () => {
  const view = mount();
  await view.findByRole("treeitem", { name: "src" });
  ipc.fsSearch.mockResolvedValue({
    hits: [{ path: folder, rel: "src", name: "src", is_dir: true, score: 1 }],
    cancelled: false,
    truncated: false,
  });
  fireEvent.click(view.getByRole("button", { name: "Search files" }));
  flush();
  const input = view.getByRole("textbox", { name: "Search files" });
  fireEvent.input(input, { target: { value: "sr" } });
  flush();
  await view.findByTitle(folder);
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(view.queryByRole("textbox", { name: "Search files" })).toBeNull();
  await waitFor(() =>
    expect(
      view.getByRole("treeitem", { name: "src" }).getAttribute("aria-selected"),
    ).toBe("true"),
  );
});

it("plans pointer moves and routes Alt-drag and native drops through copy", async () => {
  const moved = `${folder}/index.ts`;
  ipc.explorerPlanMove.mockResolvedValue([
    { from: file, to: moved, name: "index.ts" },
  ]);
  const onPathRenamed = vi.fn();
  const view = mount({ onPathRenamed });
  const source = await view.findByRole("treeitem", { name: "index.ts" });
  const destination = view.getByRole("treeitem", { name: "src" });
  vi.mocked(document.elementFromPoint).mockReturnValue(destination);
  fireEvent.pointerDown(source, {
    pointerId: 1,
    button: 0,
    clientX: 1,
    clientY: 1,
  });
  fireEvent.pointerMove(window, { pointerId: 1, clientX: 10, clientY: 30 });
  flush();
  expect(destination.classList.contains("ring-1")).toBe(true);
  fireEvent.pointerUp(window, { pointerId: 1, clientX: 10, clientY: 30 });
  await waitFor(() =>
    expect(onPathRenamed).toHaveBeenCalledWith(file, moved, null),
  );
  expect(ipc.explorerPlanMove).toHaveBeenCalledWith(
    "root-id",
    [file],
    folder,
    true,
  );
  expect(ipc.explorerMove).toHaveBeenCalledWith("root-id", file, moved, null);

  fireEvent.pointerDown(source, {
    pointerId: 2,
    button: 0,
    clientX: 1,
    clientY: 1,
  });
  fireEvent.pointerMove(window, {
    pointerId: 2,
    clientX: 10,
    clientY: 30,
    altKey: true,
  });
  fireEvent.pointerUp(window, {
    pointerId: 2,
    clientX: 10,
    clientY: 30,
    altKey: true,
  });
  expect(ipc.explorerCopy).toHaveBeenCalledWith(
    "root-id",
    [file],
    folder,
    true,
  );

  drop({
    payload: {
      type: "drop",
      position: { x: 10, y: 30 },
      paths: ["/outside/picture.png"],
    },
  });
  expect(ipc.explorerCopy).toHaveBeenCalledWith(
    "root-id",
    ["/outside/picture.png"],
    folder,
    false,
  );
});

it("requires a second delete action and uses the native file clipboard", async () => {
  const view = mount();
  const row = await view.findByRole("treeitem", { name: "index.ts" });
  fireEvent.contextMenu(row);
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "Copy File" }));
  flush();
  expect(ipc.explorerClipboardSet).toHaveBeenCalledWith("root-id", [file]);

  fireEvent.contextMenu(row);
  flush();
  const paste = await screen.findByRole("menuitem", { name: "Paste" });
  expect(paste.textContent).toMatch(/(?:Ctrl\+|⌘)V/);
  fireEvent.click(paste);
  flush();
  await waitFor(() =>
    expect(ipc.explorerPaste).toHaveBeenCalledWith("root-id", root),
  );

  fireEvent.contextMenu(row);
  flush();
  const remove = await screen.findByRole("menuitem", { name: "Delete" });
  expect(remove.dataset.variant).toBe("destructive");
  fireEvent.click(remove);
  flush();
  expect(ipc.explorerDelete).not.toHaveBeenCalled();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Click again to confirm" }),
  );
  flush();
  expect(ipc.explorerDelete).toHaveBeenCalledWith("root-id", [file]);
});

function delayFileCopy() {
  let finish!: (error?: string) => void;
  ipc.explorerClipboardSet.mockReturnValueOnce(
    new Promise<void>((resolve, reject) => {
      finish = (error) => (error ? reject(error) : resolve());
    }),
  );
  return finish;
}

it("orders keyboard and menu copies before paste and snapshots the target", async () => {
  const first = delayFileCopy();
  const second = delayFileCopy();
  const view = mount();
  const row = await view.findByRole("treeitem", { name: "index.ts" });
  const tree = view.getByRole("tree");
  fireEvent.contextMenu(row);
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "Copy File" }));
  flush();
  fireEvent.keyDown(tree, { key: "Home" });
  flush();
  fireEvent.keyDown(tree, { key: "c", ctrlKey: true });
  fireEvent.keyDown(tree, { key: "End" });
  flush();
  fireEvent.keyDown(tree, { key: "v", ctrlKey: true });
  fireEvent.keyDown(tree, { key: "v", ctrlKey: true });
  fireEvent.keyDown(tree, { key: "Home" });
  flush();
  expect(ipc.explorerClipboardSet.mock.calls).toEqual([["root-id", [file]]]);
  expect(ipc.explorerPaste).not.toHaveBeenCalled();
  first();
  await waitFor(() =>
    expect(ipc.explorerClipboardSet).toHaveBeenNthCalledWith(2, "root-id", [
      folder,
    ]),
  );
  expect(ipc.explorerPaste).not.toHaveBeenCalled();
  second();
  await waitFor(() =>
    expect(ipc.explorerPaste.mock.calls).toEqual([["root-id", root]]),
  );
});

it("skips a paste after copy fails and lets the next copy through", async () => {
  const onError = vi.fn();
  ipc.explorerClipboardSet.mockRejectedValueOnce("source missing");
  const view = mount({ onError });
  await view.findByRole("treeitem", { name: "index.ts" });
  const tree = view.getByRole("tree");
  fireEvent.keyDown(tree, { key: "End" });
  flush();
  const copyPaste = () => {
    fireEvent.keyDown(tree, { key: "c", ctrlKey: true });
    fireEvent.keyDown(tree, { key: "v", ctrlKey: true });
  };
  copyPaste();
  await waitFor(() =>
    expect(onError).toHaveBeenCalledWith(
      "Could not copy files: source missing",
    ),
  );
  expect(onError).toHaveBeenCalledTimes(1);
  expect(ipc.explorerPaste).not.toHaveBeenCalled();
  copyPaste();
  await waitFor(() => expect(ipc.explorerPaste).toHaveBeenCalledTimes(1));
});

it.each([true, false])(
  "drops a closed workspace's paste and shares its copy result with the next workspace (success: %s)",
  async (success) => {
    const finish = delayFileCopy();
    const onError = vi.fn();
    const view = mount({ onError });
    const row = await view.findByRole("treeitem", { name: "index.ts" });
    fireEvent.contextMenu(row);
    flush();
    fireEvent.click(await screen.findByRole("menuitem", { name: "Copy File" }));
    flush();
    fireEvent.contextMenu(row);
    flush();
    fireEvent.click(await screen.findByRole("menuitem", { name: "Paste" }));
    view.unmount();
    ipc.explorerOpen.mockResolvedValueOnce("next-id");
    const next = mount({ spaceId: "other", onError });
    await next.findByRole("treeitem", { name: "index.ts" });
    fireEvent.keyDown(next.getByRole("tree"), { key: "v", ctrlKey: true });
    expect(ipc.explorerPaste).not.toHaveBeenCalled();
    finish(success ? undefined : "source removed");
    if (success) {
      await waitFor(() =>
        expect(ipc.explorerPaste.mock.calls).toEqual([["next-id", null]]),
      );
      expect(onError).not.toHaveBeenCalled();
    } else {
      await waitFor(() =>
        expect(onError).toHaveBeenCalledExactlyOnceWith(
          "Could not copy files: source removed",
        ),
      );
      expect(ipc.explorerPaste).not.toHaveBeenCalled();
    }
  },
);

it.each(["removed", "replaced with a file", "unchanged"])(
  "keeps the queued folder destination when it is %s",
  async (change) => {
    const finish = delayFileCopy();
    const onError = vi.fn();
    const view = mount({ onError });
    await view.findByRole("treeitem", { name: "index.ts" });
    const tree = view.getByRole("tree");
    fireEvent.keyDown(tree, { key: "End" });
    flush();
    fireEvent.keyDown(tree, { key: "c", ctrlKey: true });
    fireEvent.keyDown(tree, { key: "Home" });
    flush();
    fireEvent.keyDown(tree, { key: "v", ctrlKey: true });
    if (change === "replaced with a file")
      setNodes({ ...nodes(), [folder]: node("src", "file") });
    else if (change === "removed")
      setNodes({
        [root]: { ...empty, children: [file] },
        [file]: node("index.ts", "file"),
      });
    flush();
    finish();
    if (change === "unchanged") {
      await waitFor(() =>
        expect(ipc.explorerPaste).toHaveBeenCalledExactlyOnceWith(
          "root-id",
          folder,
        ),
      );
      expect(onError).not.toHaveBeenCalled();
    } else {
      await waitFor(() => expect(onError).toHaveBeenCalledOnce());
      expect(ipc.explorerPaste).not.toHaveBeenCalled();
    }
  },
);

it("does not apply a paste completion from a different workspace", async () => {
  const [distro, setDistro] = createSignal("Ubuntu");
  let finishPaste: (result: { created: string[]; failed: [] }) => void =
    () => {};
  ipc.explorerPaste.mockReturnValueOnce(
    new Promise((resolve) => {
      finishPaste = resolve;
    }),
  );
  ipc.explorerOpen.mockImplementation((_space, _root, workspace) =>
    Promise.resolve(workspace.distro),
  );
  const view = mount({
    get workspace() {
      return { kind: "wsl" as const, distro: distro() };
    },
  });
  const row = await view.findByRole("treeitem", { name: "index.ts" });
  fireEvent.contextMenu(row);
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: /^Paste/ }));
  expect(ipc.explorerPaste).toHaveBeenCalledWith("Ubuntu", root);

  setDistro("Debian");
  flush();
  await waitFor(() =>
    expect(native.retainTopic).toHaveBeenCalledWith("explorer:Debian"),
  );
  finishPaste({ created: [file], failed: [] });
  await Promise.resolve();
  flush();
  await waitFor(() =>
    expect(
      view
        .getByRole("treeitem", { name: "index.ts" })
        .getAttribute("aria-selected"),
    ).toBe("false"),
  );
});

it("uses native search after a debounce and opens its focused file", async () => {
  const view = mount();
  await view.findByRole("treeitem", { name: "index.ts" });
  ipc.fsSearch.mockResolvedValue({
    hits: [
      {
        path: file,
        rel: "index.ts",
        name: "index.ts",
        is_dir: false,
        score: 1,
      },
    ],
    cancelled: false,
    truncated: false,
  });
  fireEvent.click(view.getByRole("button", { name: "Search files" }));
  flush();
  const input = view.getByRole("textbox", { name: "Search files" });
  fireEvent.input(input, { target: { value: "index" } });
  flush();
  expect(ipc.fsSearch).not.toHaveBeenCalled();
  await waitFor(() => expect(ipc.fsSearch).toHaveBeenCalled());
  await view.findByTitle(file);
  expect(ipc.fsSearch).toHaveBeenCalledWith(
    root,
    "index",
    200,
    null,
    false,
    "explorer-search",
    false,
    false,
  );
  expectKeysLeftToIme(input, ["Enter", "Escape", "ArrowDown", "ArrowUp"]);
  expect(view.open).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(view.open).toHaveBeenCalledExactlyOnceWith(file);
  ipc.fsSearch.mockResolvedValueOnce({
    hits: [],
    cancelled: true,
    truncated: false,
  });
  fireEvent.input(input, { target: { value: "different" } });
  flush();
  expect(await view.findByText("No matches")).toBeTruthy();
  expect(view.queryByTitle(file)).toBeNull();

  fireEvent.keyDown(input, { key: "Escape" });
  flush();
  expect(view.queryByRole("textbox", { name: "Search files" })).toBeNull();
  await waitFor(() =>
    expect(document.activeElement).toBe(view.getByRole("tree")),
  );
});

it("rechecks an overwrite after confirmation and passes only the native conflict token", async () => {
  const moved = `${folder}/index.ts`;
  ipc.explorerPlanMove.mockResolvedValue([
    { from: file, to: moved, name: "index.ts" },
  ]);
  ipc.explorerMove.mockResolvedValueOnce({
    status: "conflict",
    replaceable: true,
    token: "conflict-token",
  });
  const canReplacePath = vi.fn().mockResolvedValue(true);
  const warning = vi.spyOn(toast, "warning").mockReturnValue("move-conflict");
  const view = mount({ canReplacePath });
  const source = await view.findByRole("treeitem", { name: "index.ts" });
  const destination = view.getByRole("treeitem", { name: "src" });
  vi.mocked(document.elementFromPoint).mockReturnValue(destination);
  fireEvent.pointerDown(source, {
    pointerId: 1,
    button: 0,
    clientX: 0,
    clientY: 0,
  });
  fireEvent.pointerMove(window, { pointerId: 1, clientX: 20, clientY: 20 });
  fireEvent.pointerUp(window, { pointerId: 1, clientX: 20, clientY: 20 });
  await waitFor(() => expect(warning).toHaveBeenCalledTimes(1));
  expect(ipc.explorerMove).toHaveBeenCalledTimes(1);
  expect(canReplacePath).toHaveBeenCalledWith(moved, null);
  warning.mock.calls[0]?.[1]?.action?.onClick?.(new MouseEvent("click"));
  await waitFor(() =>
    expect(ipc.explorerMove).toHaveBeenLastCalledWith(
      "root-id",
      file,
      moved,
      "conflict-token",
    ),
  );
  expect(canReplacePath).toHaveBeenCalledTimes(2);
});

it("reveals WSL paths through the host and writes relative paths through the native clipboard", async () => {
  const view = mount({ workspace: { kind: "wsl", distro: "Ubuntu" } });
  const row = await view.findByRole("treeitem", { name: "index.ts" });
  fireEvent.contextMenu(row);
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: /^Reveal in / }));
  expect(native.reveal).toHaveBeenCalledWith(
    "//wsl.localhost/Ubuntu/workspace/index.ts",
  );

  fireEvent.contextMenu(row);
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Copy Relative Path" }),
  );
  expect(ipc.explorerRelativePath).toHaveBeenCalledWith("root-id", file);
  await waitFor(() =>
    expect(native.writeText).toHaveBeenCalledWith("index.ts"),
  );
});
async function pathMenu() {
  const view = mount();
  const fileRow = await view.findByRole("treeitem", { name: "index.ts" });
  return async (name: "Copy Path" | "Copy Relative Path") => {
    fireEvent.contextMenu(fileRow);
    flush();
    fireEvent.click(await screen.findByRole("menuitem", { name }));
  };
}

it("keeps a pending relative copy and the next absolute path in request order", async () => {
  const copy = await pathMenu();
  let resolve!: (path: string) => void;
  ipc.explorerRelativePath.mockReturnValueOnce(
    new Promise((ready) => {
      resolve = ready;
    }),
  );
  await copy("Copy Relative Path");
  const relative = readTerminalClipboard();
  await copy("Copy Path");
  const absolute = readTerminalClipboard();
  resolve("folder name/index.ts");
  await expect(relative).resolves.toBe("folder name/index.ts");
  await expect(absolute).resolves.toBe(file);
  expect(native.writeText.mock.calls).toEqual([
    ["folder name/index.ts"],
    [file],
  ]);
  expect(native.readText).not.toHaveBeenCalled();
});

it("waits for the native path write and suppresses stale paste after a failure", async () => {
  const onError = vi.fn();
  const view = mount({ onError });
  const row = await view.findByRole("treeitem", { name: "index.ts" });
  let fail!: (reason: Error) => void;
  native.writeText.mockReturnValueOnce(
    new Promise((_, reject) => {
      fail = reject;
    }),
  );
  fireEvent.contextMenu(row);
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "Copy Path" }));
  const paste = readTerminalClipboard();
  await waitFor(() => expect(native.writeText).toHaveBeenCalledWith(file));
  fail(new Error("busy"));
  await expect(paste).resolves.toBeNull();
  expect(native.readText).not.toHaveBeenCalled();
  await waitFor(() => expect(onError).toHaveBeenCalledOnce());
});

it("discards a late relative path after closing the source explorer", async () => {
  const copy = await pathMenu();
  let resolve!: (path: string) => void;
  ipc.explorerRelativePath.mockReturnValueOnce(
    new Promise((ready) => {
      resolve = ready;
    }),
  );
  await copy("Copy Relative Path");
  const paste = readTerminalClipboard();
  cleanup();
  resolve("stale");
  await expect(paste).resolves.toBeNull();
  expect(native.writeText).not.toHaveBeenCalled();
  expect(native.readText).not.toHaveBeenCalled();
});

it("keeps the inline rename mounted while scrolling", async () => {
  const paths = Array.from(
    { length: 100 },
    (_, index) => `${root}/file-${index}.txt`,
  );
  setNodes({
    ...Object.fromEntries(
      paths.map((path, index) => [path, node(`file-${index}.txt`, "file")]),
    ),
    [root]: { ...empty, children: paths },
  });
  const view = mount();
  const first = await view.findByRole("treeitem", { name: "file-0.txt" });
  fireEvent.click(first);
  flush();
  const tree = view.getByRole("tree");
  fireEvent.keyDown(tree, { key: "F2" });
  flush();
  expect(view.getByRole("textbox", { name: "Rename" })).toBeTruthy();
  tree.scrollTop = 1000;
  fireEvent.scroll(tree);
  flush();
  expect(view.getByRole("textbox", { name: "Rename" })).toBeTruthy();
});

it("requires a fresh Space press to confirm trash", async () => {
  const view = mount();
  const row = await view.findByRole("treeitem", { name: "index.ts" });
  fireEvent.contextMenu(row);
  flush();
  const remove = await screen.findByRole("menuitem", { name: "Delete" });
  remove.focus();
  fireEvent.keyDown(remove, { key: " ", code: "Space", repeat: false });
  flush();
  const confirm = screen.getByRole("menuitem", {
    name: "Click again to confirm",
  });
  expect(confirm).toBe(remove);
  fireEvent.keyDown(confirm, { key: " ", code: "Space", repeat: true });
  flush();
  expect(ipc.explorerDelete).not.toHaveBeenCalled();
  fireEvent.keyDown(confirm, { key: " ", code: "Space" });
  expect(ipc.explorerDelete).toHaveBeenCalledWith("root-id", [file]);
});

it("renames files and folders from the context menu with the F2 shortcut", async () => {
  const dottedDir = `${root}/app.v1`;
  const renamedDir = `${root}/app.v2`;
  ipc.explorerRename.mockResolvedValue(renamedDir);
  setNodes({
    [root]: { ...empty, children: [dottedDir, file] },
    [dottedDir]: node("app.v1", "dir"),
    [file]: node("index.ts", "file"),
  });
  const onPathRenamed = vi.fn();
  const view = mount({ onPathRenamed });
  const fileRow = await view.findByRole("treeitem", { name: "index.ts" });
  const dirRow = view.getByRole("treeitem", { name: "app.v1" });
  const tree = view.getByRole("tree");

  fireEvent.contextMenu(fileRow);
  flush();
  const fileRename = await screen.findByRole("menuitem", { name: "Rename" });
  expect(fileRename.textContent).toContain("F2");
  fireEvent.click(fileRename);
  flush();
  const fileInput = view.getByRole("textbox", {
    name: "Rename",
  }) as HTMLInputElement;
  expect(fileInput.value).toBe("index.ts");
  expect(fileInput.selectionStart).toBe(0);
  expect(fileInput.selectionEnd).toBe("index".length);
  expect(document.activeElement).toBe(fileInput);
  fireEvent.keyDown(fileInput, { key: "Escape" });
  flush();
  expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();
  expect(ipc.explorerRename).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(tree);

  fireEvent.contextMenu(dirRow);
  flush();
  const dirRename = await screen.findByRole("menuitem", { name: "Rename" });
  expect(dirRename.textContent).toContain("F2");
  fireEvent.click(dirRename);
  flush();
  const dirInput = view.getByRole("textbox", {
    name: "Rename",
  }) as HTMLInputElement;
  expect(dirInput.value).toBe("app.v1");
  expect(dirInput.selectionStart).toBe(0);
  expect(dirInput.selectionEnd).toBe("app.v1".length);
  fireEvent.input(dirInput, { target: { value: "app.v2" } });
  fireEvent.keyDown(dirInput, { key: "Enter" });
  flush();
  await waitFor(() =>
    expect(onPathRenamed).toHaveBeenCalledWith(dottedDir, renamedDir, null),
  );
  expect(ipc.explorerRename).toHaveBeenCalledExactlyOnceWith(
    "root-id",
    dottedDir,
    "app.v2",
  );
  expect(document.activeElement).toBe(tree);

  fireEvent.contextMenu(tree);
  flush();
  await screen.findByRole("menuitem", { name: "Refresh" });
  expect(screen.queryByRole("menuitem", { name: "Rename" })).toBeNull();
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  flush();

  const currentDirRow = view.getByRole("treeitem", { name: "app.v1" });
  const currentFileRow = view.getByRole("treeitem", { name: "index.ts" });
  fireEvent.click(currentDirRow);
  fireEvent.click(currentFileRow, { shiftKey: true });
  flush();
  fireEvent.contextMenu(currentFileRow);
  flush();
  await screen.findByRole("menuitem", { name: "Copy Files" });
  expect(screen.queryByRole("menuitem", { name: "Rename" })).toBeNull();
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  flush();

  fireEvent.click(currentDirRow);
  fireEvent.dblClick(currentDirRow);
  flush();
  expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();

  fireEvent.click(currentFileRow);
  fireEvent.dblClick(currentFileRow);
  flush();
  expect(view.getByRole("textbox", { name: "Rename" })).toBeTruthy();
});

it("triggers F2 rename only for a single selected item without modifiers", async () => {
  const view = mount();
  const dirRow = await view.findByRole("treeitem", { name: "src" });
  const fileRow = view.getByRole("treeitem", { name: "index.ts" });
  const tree = view.getByRole("tree");

  fireEvent.click(dirRow);
  flush();
  for (const init of [
    { shiftKey: true },
    { altKey: true },
    { ctrlKey: true },
    { metaKey: true },
    { repeat: true },
  ]) {
    expect(fireEvent.keyDown(tree, { key: "F2", ...init })).toBe(true);
    flush();
    expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();
  }

  expect(fireEvent.keyDown(tree, { key: "F2" })).toBe(false);
  flush();
  const dirInput = view.getByRole("textbox", {
    name: "Rename",
  }) as HTMLInputElement;
  expect(dirInput.value).toBe("src");
  fireEvent.keyDown(dirInput, { key: "Escape" });
  flush();

  fireEvent.click(fileRow, { shiftKey: true });
  flush();
  expect(fireEvent.keyDown(tree, { key: "F2" })).toBe(true);
  flush();
  expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();

  // Removing the anchored item shrinks multi-selection back to one item.
  setNodes({
    [root]: { ...empty, children: [folder] },
    [folder]: node("src", "dir"),
  });
  flush();
  expect(fireEvent.keyDown(tree, { key: "F2" })).toBe(false);
  flush();
  const remainingInput = view.getByRole("textbox", {
    name: "Rename",
  }) as HTMLInputElement;
  expect(remainingInput.value).toBe("src");
  fireEvent.keyDown(remainingInput, { key: "Escape" });
  flush();

  const outside = document.createElement("input");
  document.body.append(outside);
  outside.focus();
  expect(fireEvent.keyDown(outside, { key: "F2" })).toBe(true);
  flush();
  expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();
  outside.remove();
});

it("keeps external focus on blur and recovers when a rename target disappears", async () => {
  const renamed = `${root}/main.ts`;
  ipc.explorerRename.mockResolvedValue(renamed);
  const view = mount();
  const fileRow = await view.findByRole("treeitem", { name: "index.ts" });
  const tree = view.getByRole("tree");

  const outside = document.createElement("button");
  outside.type = "button";
  document.body.append(outside);

  fireEvent.click(fileRow);
  flush();
  fireEvent.keyDown(tree, { key: "F2" });
  flush();
  const input = view.getByRole("textbox", { name: "Rename" });
  fireEvent.input(input, { target: { value: "main.ts" } });
  outside.focus();
  fireEvent.blur(input, { relatedTarget: outside });
  flush();
  await waitFor(() =>
    expect(ipc.explorerRename).toHaveBeenCalledWith("root-id", file, "main.ts"),
  );
  expect(document.activeElement).toBe(outside);
  outside.remove();

  // Target removed while the context menu is open.
  const currentFileRow = view.getByRole("treeitem", { name: "index.ts" });
  fireEvent.contextMenu(currentFileRow);
  flush();
  const renameMenu = await screen.findByRole("menuitem", { name: "Rename" });
  setNodes({
    [root]: { ...empty, children: [folder] },
    [folder]: node("src", "dir"),
  });
  flush();
  fireEvent.click(renameMenu);
  flush();
  expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();

  // Tree remains interactive and clears edit if a rename target vanishes mid-edit.
  const dirRow = view.getByRole("treeitem", { name: "src" });
  fireEvent.click(dirRow);
  flush();
  fireEvent.keyDown(tree, { key: "F2" });
  flush();
  expect(view.getByRole("textbox", { name: "Rename" })).toBeTruthy();
  setNodes({
    [root]: { ...empty, children: [file] },
    [file]: node("index.ts", "file"),
  });
  flush();
  expect(view.queryByRole("textbox", { name: "Rename" })).toBeNull();
  const restoredFile = view.getByRole("treeitem", { name: "index.ts" });
  fireEvent.click(restoredFile);
  flush();
  expect(restoredFile.getAttribute("aria-selected")).toBe("true");
});
