import { createExplorerDrag } from "@/features/explorer/drag";
import { createRoot, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { createTerminalFileDrop } from "../terminalFileDrop";

const mocks = vi.hoisted(() => ({
  ptySessionShell: vi.fn(),
  ptyForLeaf: vi.fn(),
  paste: vi.fn(),
  native: false,
  listen: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => mocks.native }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: mocks.listen }),
}));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: mocks.ptyForLeaf,
  pasteIntoGhosttySession: mocks.paste,
}));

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

it("routes one native subscription to the terminal or explorer underneath the drop", async () => {
  mocks.native = true;
  mocks.paste.mockClear();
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
