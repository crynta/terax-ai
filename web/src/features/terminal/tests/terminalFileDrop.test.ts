import { workspacePath } from "@/core/desktopPaths";
import { createExplorerDrag } from "@/features/explorer/drag";
import { createRoot, flush } from "solid-js";
import { beforeEach, expect, it, onTestFinished, vi } from "vitest";
import { createTerminalFileDrop } from "../terminalFileDrop";

const mocks = vi.hoisted(() => ({
  ptySessionShell: vi.fn(),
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

it.each([
  ["C:\\Users\\me\\a b.txt", "/mnt/c/Users/me/a b.txt"],
  ["D:/work", "/mnt/d/work"],
  ["\\\\?\\E:\\long path\\file", "/mnt/e/long path/file"],
  ["\\\\?\\UNC\\wsl$\\UBUNTU\\home\\me", "/home/me"],
  ["\\\\?\\UNC\\elsewhere\\share", "\\\\?\\UNC\\elsewhere\\share"],
  ["\\\\wsl.localhost\\Ubuntu\\home\\me", "/home/me"],
  ["\\\\wsl$\\Ubuntu", "/"],
  ["/home/me", "/home/me"],
  ["/home/me/a\\b", "/home/me/a\\b"],
  ["\\\\wsl$\\Debian\\home\\me", "\\\\wsl$\\Debian\\home\\me"],
])("maps the dropped host path %s into the WSL namespace", (path, expected) => {
  expect(workspacePath(path, { kind: "wsl", distro: "Ubuntu" })).toBe(expected);
});

it("leaves dropped paths alone outside a WSL workspace", () => {
  expect(workspacePath("C:\\Users\\me", { kind: "local" })).toBe(
    "C:\\Users\\me",
  );
  expect(workspacePath("/home/me", undefined)).toBe("/home/me");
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
    createTerminalFileDrop({
      workspace: () => ({ kind: "wsl", distro: "Ubuntu" }),
    });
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
    send({
      payload: {
        type: "drop",
        paths: ["/tmp/path", "C:\\a b", "\\\\wsl$\\UBUNTU\\home\\me"],
        position,
      },
    });
    await vi.waitFor(() =>
      expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(
        7,
        "/tmp/path '/mnt/c/a b' /home/me ",
      ),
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
