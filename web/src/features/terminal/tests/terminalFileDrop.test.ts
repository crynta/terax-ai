import { createExplorerDrag } from "@/features/explorer/drag";
import { createRoot, flush } from "solid-js";
import { beforeEach, expect, it, onTestFinished, vi } from "vitest";
import type { GhosttyTerminalModelApi } from "../ghostty/GhosttyTerminalModel";
import { GhosttyInputController } from "../ghostty/input/GhosttyInputController";
import { prepareWslDrop } from "../lib/wslDrop";
import { createTerminalFileDrop } from "../terminalFileDrop";

const mocks = vi.hoisted(() => ({
  ptySessionShell: vi.fn(),
  terminalDriveRoots: vi.fn(),
  terminalDropPaths: vi.fn(),
  ptyForLeaf: vi.fn(),
  dropTarget: vi.fn(),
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
  ghosttyDropTarget: mocks.dropTarget,
  pasteIntoGhosttySession: mocks.paste,
}));

beforeEach(() => {
  vi.clearAllMocks();
  mocks.dropTarget.mockReturnValue((insert: () => void) => insert());
});

it.each([
  ["C:\\Users\\me\\a b.txt", "/data/c/Users/me/a b.txt"],
  ["D:/work", "/data/d/work"],
  ["\\\\?\\E:\\long path\\file", "/data/e/long path/file"],
  ["\\\\?\\UNC\\wsl$\\UBUNTU\\home\\me", "/home/me"],
  ["\\\\wsl.localhost\\Ubuntu\\home\\me", "/home/me"],
  ["\\\\wsl$\\Ubuntu", "/"],
  ["/home/me", "/home/me"],
  ["/home/me/a\\b", "/home/me/a\\b"],
])("maps %s into the selected WSL distribution", (path, expected) => {
  const drop = prepareWslDrop([path], "Ubuntu");
  const roots = drop.drives.map((letter) => `/data/${letter.toLowerCase()}`);
  expect(drop.paths(roots)).toEqual([expected]);
});

it("keeps local Windows paths out of the WSL resolver", async () => {
  const drop = setupPanes({ workspace: () => ({ kind: "local" }) });
  mocks.ptySessionShell.mockResolvedValue("pwsh.exe");
  drop.dropPath(["C:\\Users\\me", "\\\\server\\share\\my folder"], 1, 2);
  await Promise.resolve();
  expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(
    7,
    "C:\\Users\\me '\\\\server\\share\\my folder' ",
  );
  expect(mocks.terminalDriveRoots).not.toHaveBeenCalled();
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

function setupPanes(options?: Parameters<typeof createTerminalFileDrop>[0]) {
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
    ...createTerminalFileDrop(options),
  }));
  onTestFinished(() => {
    drop.dispose();
    left.remove();
    right.remove();
    Reflect.deleteProperty(document, "elementFromPoint");
  });
  return { ...drop, left, right };
}

function setupGuest() {
  let distro = "Ubuntu";
  mocks.ptySessionShell.mockResolvedValue("/bin/bash");
  const drop = setupPanes({
    workspace: () => ({ kind: "wsl", distro }),
    focus: () => ({
      spaceId: "work",
      tabId: 4,
      activeTabId: 4,
      activeLeafId: 7,
    }),
  });
  return {
    ...drop,
    switchDistro() {
      distro = "Debian";
    },
  };
}

it.each([
  { from: 4, tab: 4, leaf: 7, keep: true },
  { from: 4, tab: 4, leaf: 9, keep: false },
  { from: 3, tab: 3, leaf: 7, keep: true },
  { from: 3, tab: 4, leaf: 8, keep: true },
  { from: 3, tab: 4, leaf: 7, keep: true },
  { from: 3, tab: 4, leaf: 9, keep: false },
  { from: 3, tab: 5, leaf: 8, keep: false },
  { from: 3, tab: 5, leaf: 7, keep: false },
])(
  "checks a queued drop when focus moves from card $from to card $tab, split $leaf",
  async ({ from, tab, leaf, keep }) => {
    let activeTabId = from;
    let activeLeafId = 8;
    const drop = setupPanes({
      workspace: () => ({ kind: "wsl", distro: "Ubuntu" }),
      focus: () => ({
        spaceId: "work",
        tabId: 4,
        activeTabId,
        activeLeafId,
      }),
    });
    drop.left.tabIndex = drop.right.tabIndex = 0;
    drop.right.focus();
    mocks.ptySessionShell.mockResolvedValue("bash");
    mocks.paste.mockImplementationOnce(() => {
      drop.left.focus();
      return true;
    });
    let resolve!: (roots: string[]) => void;
    const second = new Promise<string[]>((done) => {
      resolve = done;
    });
    mocks.terminalDriveRoots
      .mockResolvedValueOnce(["/data/c"])
      .mockReturnValueOnce(second);
    drop.dropPath(["C:/one"], 1, 2);
    drop.dropPath(["D:/two"], 1, 2);
    await vi.waitFor(() =>
      expect(mocks.terminalDriveRoots).toHaveBeenCalledTimes(2),
    );
    activeLeafId = leaf;
    activeTabId = tab;
    resolve(["/data/d"]);
    await new Promise((done) => setTimeout(done, 0));
    expect(mocks.paste.mock.calls).toEqual(
      keep
        ? [
            [7, "/data/c/one "],
            [7, "/data/d/two "],
          ]
        : [[7, "/data/c/one "]],
    );
  },
);

it.each(["control", "window"])(
  "does not revive a pending or queued drop after focus returns (%s)",
  async (change) => {
    const drop = setupGuest();
    drop.left.tabIndex = drop.right.tabIndex = 0;
    drop.left.focus();
    let resolve!: (roots: string[]) => void;
    mocks.terminalDriveRoots.mockReturnValueOnce(
      new Promise<string[]>((done) => {
        resolve = done;
      }),
    );
    drop.dropPath(["C:/later"], 1, 2);
    drop.dropPath(["/home/also-later"], 1, 2);
    await vi.waitFor(() =>
      expect(mocks.terminalDriveRoots).toHaveBeenCalledOnce(),
    );
    if (change === "control") {
      drop.right.focus();
      drop.left.focus();
    } else {
      window.dispatchEvent(new Event("blur"));
      window.dispatchEvent(new Event("focus"));
    }
    resolve(["/mnt/c"]);
    await new Promise((done) => setTimeout(done, 0));
    expect(mocks.paste).not.toHaveBeenCalled();
    expect(mocks.error).not.toHaveBeenCalled();
    drop.dropPath(["/home/fresh"], 1, 2);
    await vi.waitFor(() =>
      expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(7, "/home/fresh "),
    );
  },
);

function setupInput() {
  const drop = setupGuest();
  const input = drop.left.appendChild(document.createElement("textarea"));
  input.focus();
  const send = vi.fn<NonNullable<GhosttyTerminalModelApi["nativeInput"]>>(
    () => true,
  );
  const controller = new GhosttyInputController({
    input,
    pointerTarget: drop.left,
    model: {
      nativeInput: send,
      modes: () => ({ alternateScreen: false }),
      scrollToBottom: () => false,
    } as unknown as GhosttyTerminalModelApi,
    onData: vi.fn(),
    onCopy: () => false,
    cellSize: () => ({ width: 10, height: 20 }),
    isWindows: true,
  });
  mocks.dropTarget.mockImplementation(() => controller.fileDropTarget());
  mocks.paste.mockImplementation((_: number, text: string) => {
    controller.paste(text);
    input.focus();
    return true;
  });
  onTestFinished(() => {
    controller.dispose();
    mocks.paste.mockReset();
  });
  return { ...drop, input, controller, send };
}

it.each(["stable", "return", "blur", "pty", "distro", "edit"])(
  "checks a translated drop at its clipboard queue position (%s)",
  async (change) => {
    const drop = setupInput();
    let finish!: (value: string) => void;
    drop.controller.paste(
      new Promise<string>((done) => {
        finish = done;
      }),
    );
    mocks.terminalDriveRoots.mockResolvedValueOnce(["/data/c"]);
    drop.dropPath(["C:/later"], 1, 2);
    await new Promise((done) => setTimeout(done, 0));
    if (change === "return") {
      drop.right.tabIndex = 0;
      drop.right.focus();
      drop.input.focus();
    }
    if (change === "blur") window.dispatchEvent(new Event("blur"));
    if (change === "pty") mocks.ptyForLeaf.mockReturnValue(19);
    if (change === "distro") drop.switchDistro();
    if (change === "edit") drop.controller.invalidateDropTarget();
    drop.controller.paste("after");
    finish("before");
    await new Promise((done) => setTimeout(done, 0));
    const expected =
      change === "stable"
        ? ["before", "/data/c/later ", "after"]
        : ["before", "after"];
    const pasted = drop.send.mock.calls.flatMap(([event]) =>
      event.kind === "paste" ? [event.text] : [],
    );
    expect(pasted).toEqual(expected);
  },
);

it.each([true, false])(
  "cancels a WSL lookup on a forwarded interrupt (clipboard pending: %s)",
  async (pending) => {
    const drop = setupInput();
    if (pending) drop.controller.paste(new Promise<string>(() => {}));
    let resolve!: (roots: string[]) => void;
    mocks.terminalDriveRoots.mockReturnValueOnce(
      new Promise<string[]>((done) => {
        resolve = done;
      }),
    );
    drop.dropPath(["C:/later"], 1, 2);
    await Promise.resolve();
    expect(mocks.terminalDriveRoots).toHaveBeenCalledOnce();
    drop.input.dispatchEvent(
      new KeyboardEvent("keydown", {
        ctrlKey: true,
        key: "c",
        code: "KeyC",
        cancelable: true,
      }),
    );
    expect(drop.send).toHaveBeenCalledWith(
      expect.objectContaining({ kind: "key", utf8: "c" }),
    );
    if (!pending) {
      drop.dropPath(["/home/fresh"], 1, 2);
      await Promise.resolve();
      expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(7, "/home/fresh ");
    }
    resolve(["/mnt/c"]);
    await new Promise((done) => setTimeout(done, 0));
    if (pending) expect(mocks.paste).not.toHaveBeenCalled();
    else expect(mocks.paste).toHaveBeenCalledOnce();
  },
);

it.each(["stable", "focus", "distro", "pty", "disposed"])(
  "resolves each drive once and checks the target after a slow WSL lookup (%s)",
  async (change) => {
    const drop = setupGuest();
    let resolve!: (roots: string[]) => void;
    const pending = new Promise<string[]>((done) => {
      resolve = done;
    });
    mocks.terminalDriveRoots.mockReturnValueOnce(pending);
    drop.dropPath(["C:\\work\\a b", "d:/résumé", "c:/two"], 1, 2);
    drop.dropPath(["/home/me"], 1, 2);
    await vi.waitFor(() =>
      expect(mocks.terminalDriveRoots).toHaveBeenCalledExactlyOnceWith(
        4,
        7,
        17,
        "Ubuntu",
        ["C", "D"],
      ),
    );
    expect(mocks.paste).not.toHaveBeenCalled();
    if (change === "focus") {
      drop.right.tabIndex = 0;
      drop.right.focus();
    }
    if (change === "distro") drop.switchDistro();
    if (change === "pty") mocks.ptyForLeaf.mockReturnValue(18);
    if (change === "disposed") drop.dispose();
    resolve(["/media/c", "/disk/D"]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    if (change === "stable")
      expect(mocks.paste.mock.calls).toEqual([
        [7, "'/media/c/work/a b' '/disk/D/résumé' /media/c/two "],
        [7, "/home/me "],
      ]);
    else expect(mocks.paste).not.toHaveBeenCalled();
    expect(mocks.error).not.toHaveBeenCalled();
  },
);

it.each([
  "\\\\wsl$\\Debian\\home\\me",
  "\\\\server\\share",
  "C:relative",
  "\\\\?\\UNC\\other\\share",
  "\\\\.\\C:\\temp",
  "C:\\..\\outside",
])(
  "refuses a mixed drop with an ambiguous WSL source %s before looking up drives",
  async (path) => {
    const drop = setupGuest();
    drop.dropPath(["C:/valid", path], 1, 2);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(mocks.paste).not.toHaveBeenCalled();
    expect(mocks.terminalDriveRoots).not.toHaveBeenCalled();
    expect(mocks.ptySessionShell).not.toHaveBeenCalled();
    expect(mocks.error).toHaveBeenCalledOnce();
  },
);

it.each([
  "Drive unavailable",
  "WSL drive lookup timed out. Drop the files again.",
])(
  "reports %s without guessing a mount or pasting a partial drop",
  async (message) => {
    const drop = setupGuest();
    mocks.terminalDriveRoots.mockRejectedValueOnce(message);
    drop.dropPath(["C:/notes", "/tmp/file"], 1, 2);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(mocks.paste).not.toHaveBeenCalled();
    expect(mocks.error).toHaveBeenCalledExactlyOnceWith(message);
  },
);

it.each(["replaced", "hidden", "focus moved"])(
  "discards a pending drop when the destination changes (%s)",
  async (change) => {
    const { left, right, dropPath } = setupPanes();
    mocks.ptySessionShell.mockResolvedValue("bash");
    expect(dropPath(["/tmp/file"], 1, 2)).toBe(true);
    if (change === "replaced") {
      const replacement = left.cloneNode(true) as HTMLElement;
      left.replaceWith(replacement);
      onTestFinished(() => replacement.remove());
    } else if (change === "hidden") {
      const tab = document.body.appendChild(document.createElement("div"));
      tab.append(left);
      tab.hidden = true;
      onTestFinished(() => tab.remove());
    } else {
      right.tabIndex = 0;
      right.focus();
      expect(document.activeElement).toBe(right);
    }
    await Promise.resolve();
    expect(mocks.paste).not.toHaveBeenCalled();
    expect(mocks.error).not.toHaveBeenCalled();
  },
);

it.each([
  ["NUL", "\x00"],
  ["line feed", "\n"],
  ["carriage return", "\r"],
  ["tab", "\t"],
  ["escape", "\x1b"],
  ["delete", "\x7f"],
  ["C1", "\u0085"],
])("rejects the entire drop when a path contains %s", async (_, control) => {
  const { dropPath } = setupPanes();
  mocks.ptySessionShell.mockResolvedValue("bash");
  dropPath(["/tmp/valid", `/tmp/a${control}b`], 1, 2);
  await Promise.resolve();
  expect(mocks.ptySessionShell).not.toHaveBeenCalled();
  expect(mocks.paste).not.toHaveBeenCalled();
});

it("ignores a late shell error when the split is hidden", async () => {
  const { left, dropPath } = setupPanes();
  mocks.ptySessionShell.mockRejectedValueOnce("busy");
  dropPath(["first"], 1, 2);
  left.dataset.paneHidden = "true";
  await Promise.resolve();
  await Promise.resolve();
  expect(mocks.paste).not.toHaveBeenCalled();
  expect(mocks.error).not.toHaveBeenCalled();
});

it("keeps queued paths when the first paste focuses the destination", async () => {
  const { dropPath, left, right } = setupPanes();
  left.tabIndex = 0;
  right.tabIndex = 0;
  right.focus();
  mocks.ptySessionShell.mockResolvedValue("bash");
  mocks.paste.mockImplementationOnce(() => {
    left.focus();
    return true;
  });
  dropPath(["first"], 1, 2);
  dropPath(["second"], 1, 2);
  await Promise.resolve();
  expect(mocks.paste.mock.calls).toEqual([
    [7, "first "],
    [7, "second "],
  ]);
});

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
  mocks.terminalDriveRoots.mockResolvedValue(["/windows/c"]);
  const copy = vi.fn();
  const dispose = createRoot((dispose) => {
    createTerminalFileDrop({
      workspace: () => ({ kind: "wsl", distro: "Ubuntu" }),
      focus: () => ({
        spaceId: "work",
        tabId: 4,
        activeTabId: 4,
        activeLeafId: 7,
      }),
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
        "/tmp/path '/windows/c/a b' /home/me ",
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
