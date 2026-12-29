import { createExplorerDrag } from "@/features/explorer/drag";
import { createRoot, flush } from "solid-js";
import { beforeEach, expect, it, onTestFinished, vi } from "vitest";
import { createTerminalFileDrop } from "../terminalFileDrop";

const mocks = vi.hoisted(() => ({
  ptySessionShell: vi.fn(),
  terminalDropPaths: vi.fn(),
  ptyForLeaf: vi.fn(),
  paste: vi.fn(),
  error: vi.fn(),
  native: false,
  listen: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@/ui/toast", () => ({ toast: { error: mocks.error } }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => mocks.native }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: mocks.listen }),
}));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: mocks.ptyForLeaf,
  pasteIntoGhosttySession: mocks.paste,
}));

beforeEach(() => {
  vi.clearAllMocks();
});

it("targets only terminal leaves, quotes paths for the live shell and drops obsolete results", async () => {
  const pane = document.createElement("div");
  pane.dataset.terminalDropLeaf = "7";
  const nested = pane.appendChild(document.createElement("div"));
  document.body.append(pane);
  const point = vi.fn().mockReturnValue(nested);
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: point,
  });
  mocks.ptyForLeaf.mockReturnValue(13);
  mocks.ptySessionShell.mockResolvedValue("/bin/zsh");
  const drop = createRoot((dispose) => ({
    dispose,
    ...createTerminalFileDrop(),
  }));
  try {
    expect(drop.updateTarget(1, 2)).toBe(true);
    flush();
    expect(drop.target()).toBe(7);
    expect(drop.dropPath(["/tmp/Some File"], 1, 2)).toBe(true);
    flush();
    expect(drop.target()).toBeNull();
    await Promise.resolve();
    expect(mocks.ptySessionShell).toHaveBeenCalledWith(13);
    expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(7, "'/tmp/Some File' ");

    expect(drop.dropPath(["/tmp/late"], 1, 2)).toBe(true);
    mocks.ptyForLeaf.mockReturnValue(14);
    await Promise.resolve();
    expect(mocks.paste).toHaveBeenCalledOnce();
    point.mockReturnValue(document.body);
    expect(drop.dropPath(["/tmp/outside"], 1, 2)).toBe(false);
  } finally {
    drop.dispose();
    pane.remove();
    Reflect.deleteProperty(document, "elementFromPoint");
  }
});

function setupPanes() {
  const left = document.body.appendChild(document.createElement("div"));
  const right = document.body.appendChild(document.createElement("div"));
  left.dataset.terminalDropLeaf = "7";
  right.dataset.terminalDropLeaf = "8";
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: (x: number) => (x < 100 ? left : right),
  });
  mocks.ptyForLeaf.mockImplementation((leaf: number) => leaf + 10);
  const drop = createRoot((dispose) => ({
    dispose,
    ...createTerminalFileDrop(),
  }));
  onTestFinished(() => {
    drop.dispose();
    left.remove();
    right.remove();
    Reflect.deleteProperty(document, "elementFromPoint");
  });
  return drop;
}

it("keeps drops ordered in a pane without blocking other sessions", async () => {
  const drop = setupPanes();
  let resolve!: (shell: string) => void;
  const pending = new Promise<string>((done) => {
    resolve = done;
  });
  mocks.ptySessionShell
    .mockReturnValueOnce(pending)
    .mockResolvedValue("cmd.exe");
  drop.dropPath(["first file"], 1, 2);
  drop.dropPath(["second", "third"], 1, 2);
  drop.dropPath(["other pane"], 150, 2);
  await Promise.resolve();
  expect(mocks.paste.mock.calls).toEqual([[8, '"other pane" ']]);
  resolve("pwsh.exe");
  await pending;
  expect(mocks.paste.mock.calls.slice(1)).toEqual([
    [7, "'first file' "],
    [7, "second third "],
  ]);
  expect(mocks.ptySessionShell.mock.calls).toEqual([[17], [18]]);
});

it("retries after a failed lookup and ignores drops after disposal", async () => {
  const drop = setupPanes();
  mocks.ptySessionShell.mockRejectedValueOnce("busy").mockResolvedValue("bash");
  drop.dropPath(["lost"], 1, 2);
  await vi.waitFor(() => expect(mocks.error).toHaveBeenCalledWith("busy"));
  drop.dropPath(["retry"], 1, 2);
  await Promise.resolve();
  drop.dropPath(["late"], 1, 2);
  drop.dispose();
  await Promise.resolve();
  expect(mocks.paste.mock.calls).toEqual([[7, "retry "]]);
});

it("routes one native subscription to the terminal or explorer underneath the drop", async () => {
  mocks.native = true;
  const detach = vi.fn();
  const pane = document.createElement("div");
  pane.dataset.terminalDropLeaf = "7";
  const explorer = document.createElement("div");
  const file = explorer.appendChild(document.createElement("div"));
  file.dataset.fsPath = "/workspace/src";
  document.body.append(pane, explorer);
  const position = { x: 1, y: 2 };
  let send!: (event: {
    payload: { type: "drop"; paths: string[]; position: typeof position };
  }) => void;
  mocks.listen.mockImplementation(async (handler: typeof send) => {
    send = handler;
    return detach;
  });
  const point = vi.fn().mockReturnValue(pane);
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: point,
  });
  mocks.ptyForLeaf.mockReturnValue(13);
  mocks.ptySessionShell.mockResolvedValue("/bin/zsh");
  const copy = vi.fn();
  const dispose = createRoot((dispose) => {
    createTerminalFileDrop();
    createExplorerDrag({
      enabled: () => true,
      viewport: () => explorer,
      target: ({ path }) => path ?? "/workspace",
      parent: () => "/workspace",
      selected: (path) => [path],
      label: (path) => path,
      onInternalDrop: vi.fn(),
      onExternalDrop: copy,
      pathDropTarget: () => undefined,
      onError: vi.fn(),
    });
    return dispose;
  });
  try {
    flush();
    expect(mocks.listen).toHaveBeenCalledOnce();
    send({ payload: { type: "drop", paths: ["/tmp/path"], position } });
    await vi.waitFor(() =>
      expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(7, "/tmp/path "),
    );
    expect(copy).not.toHaveBeenCalled();

    point.mockReturnValue(file);
    send({ payload: { type: "drop", paths: ["/tmp/path"], position } });
    expect(copy).toHaveBeenCalledExactlyOnceWith(
      ["/tmp/path"],
      "/workspace/src",
    );
    expect(mocks.paste).toHaveBeenCalledOnce();
  } finally {
    dispose();
    mocks.native = false;
    pane.remove();
    explorer.remove();
    Reflect.deleteProperty(document, "elementFromPoint");
  }
  await vi.waitFor(() => expect(detach).toHaveBeenCalledOnce());
});

it("gives a path to an agent that runs without a shell, but not to an unknown program", async () => {
  const drop = setupPanes();
  mocks.ptySessionShell
    .mockResolvedValueOnce("/opt/homebrew/bin/claude")
    .mockResolvedValueOnce("/usr/local/bin/nu");
  drop.dropPath(["/tmp/Screen shot.png"], 1, 2);
  await vi.waitFor(() =>
    expect(mocks.paste).toHaveBeenCalledWith(7, "'/tmp/Screen shot.png' "),
  );
  drop.dropPath(["/tmp/a.png"], 150, 2);
  await vi.waitFor(() => expect(mocks.error).toHaveBeenCalled());
  expect(mocks.paste).toHaveBeenCalledOnce();
});

it("copies a fresh screenshot at once and pastes the copy", async () => {
  const drop = setupPanes();
  const fresh = "/var/folders/x/T/TemporaryItems/NSIRD_screencaptureui_a/S.png";
  let shell = (_: string) => {};
  mocks.ptySessionShell.mockReturnValue(
    new Promise((resolve) => {
      shell = resolve;
    }),
  );
  mocks.terminalDropPaths.mockResolvedValueOnce(["/cache/1/S.png", "/a.txt"]);
  drop.dropPath([fresh, "/a.txt"], 1, 2);
  expect(mocks.terminalDropPaths).toHaveBeenCalledExactlyOnceWith([
    fresh,
    "/a.txt",
  ]);
  shell("/opt/homebrew/bin/claude");
  await vi.waitFor(() =>
    expect(mocks.paste).toHaveBeenLastCalledWith(7, "/cache/1/S.png /a.txt "),
  );
  mocks.terminalDropPaths.mockRejectedValueOnce(new Error("no cache"));
  drop.dropPath([fresh], 1, 2);
  await vi.waitFor(() =>
    expect(mocks.paste).toHaveBeenLastCalledWith(7, `${fresh} `),
  );
  expect(mocks.error).not.toHaveBeenCalled();
});
