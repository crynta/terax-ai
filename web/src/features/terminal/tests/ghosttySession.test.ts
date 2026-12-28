import { ghosttyBlocks } from "@/features/terminal/ghostty/blockSessionRegistry";
import { GhosttyBlockSession } from "@/features/terminal/ghostty/ghosttyBlockSessions";
import {
  disposeGhosttySession,
  ghosttyBackendForLeaf,
  ghosttyPtyIdForLeaf,
  ghosttySessionActions,
  ghosttySessionsForDiagnostics,
  interruptGhosttySession,
  mountGhosttySession,
  submitToGhosttySession,
  typeIntoGhosttySession,
  whenGhosttySessionReady,
  writeToGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import * as promptInjection from "@/features/terminal/lib/promptInjection";
import {
  hasPendingTerminalCopy,
  readTerminalClipboard,
  writeTerminalClipboard,
} from "@/features/terminal/lib/terminalClipboard";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const clipboard = vi.hoisted(() => ({
  onCopy: (): boolean => false,
  failed: vi.fn(),
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => clipboard);

const search = vi.hoisted(() => ({
  snapshot: vi.fn(() => ({ query: "retained" })),
  suspend: vi.fn(),
  restore: vi.fn(),
  resume: vi.fn(),
}));
const renderer = vi.hoisted(() => ({
  backend: "ghostty-webgpu",
  attach: vi.fn(),
  focus: vi.fn(),
  detach: vi.fn(),
  setVisible: vi.fn(),
  setFocused: vi.fn(),
  setCursorEnabled: vi.fn(),
  setCursorOptions: vi.fn(),
  cellSize: () => ({ width: 9, height: 16 }),
  getSelectionAsync: vi.fn<() => Promise<string> | null>(),
  inputElement: () => document.createElement("textarea"),
  eventTarget: () => document.createElement("div"),
  searchController: () => search,
  dispose: vi.fn(),
}));

const createRenderer = vi.hoisted(() =>
  vi.fn(
    async (_options: {
      onError(error: Error): void;
      onResize(cols: number, rows: number): void;
    }) => renderer,
  ),
);
const fallback = vi.hoisted(() => ({
  backend: "ghostty-webgl",
  attach: vi.fn((): void => {
    throw new Error("WebGL attachment failed");
  }),
  dispose: vi.fn(),
}));
const core = vi.hoisted(() => ({
  model: {
    cols: 80,
    rows: 24,
    dispose: vi.fn(),
    selectionTextAsync: vi.fn(),
    modes: vi.fn(() => ({ bracketedPaste: true, alternateScreen: false })),
  },
  setPaneVisible: vi.fn(() => true),
}));
const native = vi.hoisted(() => vi.fn(async () => core));
const adapted = vi.hoisted(() => vi.fn(async () => core));
const refresh = vi.hoisted(() => vi.fn());
const close = vi.hoisted(() => vi.fn(async () => {}));
const openPty = vi.fn<
  Parameters<typeof mountGhosttySession>[0]["services"]["openPty"]
>(async () => ({
  id: 7,
  write: async () => {},
  resize: async () => {},
  setColors: async () => {},
  close,
  requestNativeRefresh: refresh,
}));

vi.mock("@/core/fonts", () => ({ ensureMonoFontsLoaded: async () => {} }));
vi.mock("@/features/terminal/lib/ptyPresentation", () => ({
  setLeafPresentation: vi.fn(),
  forgetLeafPresentation: vi.fn(),
}));
vi.mock("@/features/terminal/ghostty/core/nativeSession", () => ({
  createNativeSession: native,
}));
vi.mock("@/features/terminal/ghostty/adaptedCore", () => ({
  loadAdaptedCore: async () => adapted,
}));
vi.mock("@/features/terminal/ghostty/gpu/WebGpuTerminalRuntime", () => ({
  getWebGpuTerminalRuntime: async () => ({}),
}));
vi.mock("@/features/terminal/ghostty/gpu/WebGpuTerminalSurface", () => ({
  WebGpuTerminalSurface: { create: createRenderer },
}));
vi.mock("@/features/terminal/ghostty/webgl/WebGlTerminalSurface", async () => ({
  replaceSessionSurface: (await import("../ghostty/replaceSessionSurface"))
    .replaceSessionSurface,
  WebGlTerminalSurface: class {
    readonly backend = fallback.backend;
    readonly attach = fallback.attach;
    readonly dispose = fallback.dispose;
    readonly inputElement = renderer.inputElement;
    readonly eventTarget = renderer.eventTarget;
    readonly setVisible = renderer.setVisible;
    readonly setFocused = renderer.setFocused;
    readonly searchController = renderer.searchController;
  },
}));
const cancelPendingPastes = vi.hoisted(() => vi.fn());
const paste = vi.hoisted(() => vi.fn());
vi.mock("@/features/terminal/ghostty/input/GhosttyInputController", () => ({
  GhosttyInputController: class {
    cancelPendingPastes = cancelPendingPastes;
    paste = paste;
    dispose() {}
    constructor(options: { onCopy: () => boolean }) {
      clipboard.onCopy = options.onCopy;
    }
  },
}));
vi.mock("@/features/terminal/ghostty/gpu/terminalVisuals", () => ({
  fontSpecKey: JSON.stringify,
  measureTerminalFont: async (font: unknown) => ({ font }),
  readTerminalGpuTheme: () => ({
    foreground: [255, 255, 255],
    background: [0, 0, 0],
    cursor: [255, 255, 255],
    palette: [],
  }),
  rgbToInt: () => 0,
}));

const leafId = 51;
const tabId = 52;
const font = {
  family: "monospace",
  size: 14,
  lineHeight: 1.2,
  letterSpacing: 0,
  weight: "400",
};

function mount(
  container: HTMLDivElement,
  callbacks: Parameters<typeof mountGhosttySession>[0]["callbacks"] = {},
  blocks = false,
  id = leafId,
) {
  return mountGhosttySession({
    leafId: id,
    tabId,
    backend: "ghostty-webgpu",
    container,
    blocks,
    font,
    callbacks,
    services: {
      getPreferences: () => ({
        terminalCursorBlink: true,
        terminalCursorStyle: "bar",
        terminalScrollback: 2000,
        terminalShell: "",
        terminalScrollSpeed: 1,
        terminalMacOptionAsAlt: "off",
      }),
      openPty,
      showCopyFailure: clipboard.failed,
      isAgentActive: () => false,
      activateLink: () => {},
    },
  });
}

beforeEach(() => {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
});

afterEach(() => {
  clipboard.onCopy = () => false;
  Reflect.deleteProperty(document, "fonts");
  disposeGhosttySession(leafId);
  vi.clearAllMocks();
});

describe("shared terminal session", () => {
  it("cancels pending clipboard reads on a command bar interrupt", async () => {
    mount(document.createElement("div")).setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    expect(interruptGhosttySession(leafId)).toBe(true);
    expect(cancelPendingPastes).toHaveBeenCalledOnce();
  });

  it("cancels a late paste only after the terminal accepts a submission", async () => {
    const nativeInput = vi
      .fn()
      .mockReturnValueOnce(false)
      .mockReturnValue(true);
    const model = { ...core.model, nativeInput };
    native.mockResolvedValueOnce({ ...core, model });
    mount(document.createElement("div")).setPresentation(true, false);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    expect(submitToGhosttySession(leafId, "echo test")).toBe(false);
    expect(cancelPendingPastes).not.toHaveBeenCalled();
    expect(submitToGhosttySession(leafId, "echo test")).toBe(true);
    expect(cancelPendingPastes).toHaveBeenCalledOnce();
  });

  it("focuses a new terminal when the control that opened it still has focus", async () => {
    const launcher = document.body.appendChild(
      document.createElement("button"),
    );
    try {
      launcher.focus();
      mount(document.createElement("div")).setPresentation(true, true);
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      expect(renderer.focus).toHaveBeenCalledOnce();
    } finally {
      launcher.remove();
    }
  });

  it("keeps the input bar button focused when a terminal mounts", async () => {
    const bar = document.body.appendChild(document.createElement("div"));
    bar.dataset.inputBar = "";
    const button = bar.appendChild(document.createElement("button"));
    try {
      button.focus();
      mount(document.createElement("div")).setPresentation(true, true);
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      expect(renderer.focus).not.toHaveBeenCalled();
      expect(document.activeElement).toBe(button);
    } finally {
      bar.remove();
    }
  });

  it.each(["before", "during"])(
    "keeps Find focused when opened %s terminal setup until explicitly refocused",
    async (when) => {
      const find = document.body.appendChild(document.createElement("input"));
      try {
        if (when === "before") find.focus();
        mount(document.createElement("div")).setPresentation(true, true);
        if (when === "during") find.focus();
        expect(await whenGhosttySessionReady(leafId)).toBe(true);
        expect(renderer.focus).not.toHaveBeenCalled();
        ghosttySessionActions(leafId).focus();
        expect(renderer.focus).toHaveBeenCalledOnce();
      } finally {
        find.remove();
      }
    },
  );

  it.each(["wrapper", "input"])(
    "does not send input back to the previous pane while a switch is pending (%s)",
    async (holder) => {
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
      const next = leafId + 1;
      const pane = document.body.appendChild(document.createElement("div"));
      pane.dataset.paneLeaf = String(leafId);
      pane.dataset.paneFocused = "true";
      pane.tabIndex = -1;
      const surface = pane.appendChild(document.createElement("div"));
      surface.dataset.teraxGhosttySurface = "webgpu";
      const input = surface.appendChild(document.createElement("textarea"));
      const received = vi.fn();
      input.addEventListener("keydown", received);
      let blocked = holder === "wrapper";
      const focus = vi.fn(() => {
        if (!blocked) input.focus();
      });
      try {
        pane.focus();
        createRenderer.mockResolvedValueOnce({
          ...renderer,
          focus,
          inputElement: () => input,
        });
        mount(pane).setPresentation(true, true);
        expect(await whenGhosttySessionReady(leafId)).toBe(true);
        mount(document.createElement("div"), {}, false, next).setPresentation(
          true,
          false,
        );
        expect(await whenGhosttySessionReady(next)).toBe(true);
        await vi.dynamicImportSettled();
        expect(document.activeElement).toBe(blocked ? pane : input);
        ghosttySessionActions(next).focus();
        blocked = false;
        await vi.advanceTimersByTimeAsync(500);
        document.activeElement?.dispatchEvent(
          new KeyboardEvent("keydown", { key: "x" }),
        );
        expect(received).not.toHaveBeenCalled();
        expect(document.activeElement).not.toBe(input);
      } finally {
        disposeGhosttySession(next);
        pane.remove();
        vi.useRealTimers();
      }
    },
  );

  it("leaves a focused pane control alone when the renderer becomes ready", async () => {
    const pane = document.body.appendChild(document.createElement("div"));
    pane.dataset.paneLeaf = String(leafId);
    const control = pane.appendChild(document.createElement("button"));
    try {
      mount(pane).setPresentation(true, true);
      control.focus();
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      expect(renderer.focus).not.toHaveBeenCalled();
    } finally {
      pane.remove();
    }
  });

  it.each(["pending switch", "selected while loading"])(
    "checks focus when a late surface arrives (%s)",
    async (state) => {
      const next = leafId + 1;
      const selected = state === "selected while loading";
      const pane = document.body.appendChild(document.createElement("div"));
      pane.dataset.paneLeaf = String(leafId);
      pane.tabIndex = -1;
      const focus = vi.fn();
      let finish!: () => void;
      try {
        pane.focus();
        createRenderer.mockReturnValueOnce(
          new Promise((resolve) => {
            finish = () => resolve({ ...renderer, focus });
          }),
        );
        const first = mount(pane);
        first.setPresentation(true, !selected);
        await vi.waitFor(() => expect(createRenderer).toHaveBeenCalledOnce());
        const second = mount(document.createElement("div"), {}, false, next);
        second.setPresentation(true, selected);
        expect(await whenGhosttySessionReady(next)).toBe(true);
        if (selected) {
          second.setPresentation(true, false);
          first.setPresentation(true, true);
        } else {
          ghosttySessionActions(next).focus();
        }
        expect(document.activeElement).toBe(pane);
        finish();
        expect(await whenGhosttySessionReady(leafId)).toBe(true);
        expect(focus).toHaveBeenCalledTimes(selected ? 1 : 0);
      } finally {
        disposeGhosttySession(next);
        pane.remove();
      }
    },
  );

  it("keeps a finishing command from reclaiming a pending pane switch", async () => {
    const next = leafId + 1;
    const attach = vi
      .spyOn(GhosttyBlockSession.prototype, "attach")
      .mockResolvedValue();
    const input = vi
      .spyOn(renderer, "inputElement")
      .mockReturnValue(document.createElement("textarea"));
    try {
      mount(document.createElement("div"), {}, true).setPresentation(
        true,
        true,
      );
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      const blocks = ghosttyBlocks(leafId);
      if (!blocks?.modeEffect) throw new Error("Missing block input switch");
      const mode = vi.spyOn(blocks, "getMode").mockReturnValue("running");
      blocks.modeEffect();
      const focus = vi.fn();
      blocks.focus = focus;
      mount(document.createElement("div"), {}, false, next).setPresentation(
        true,
        false,
      );
      expect(await whenGhosttySessionReady(next)).toBe(true);
      ghosttySessionActions(next).focus();
      mode.mockReturnValue("prompt");
      blocks.modeEffect();
      expect(focus).not.toHaveBeenCalled();
      mode.mockRestore();
    } finally {
      disposeGhosttySession(next);
      input.mockRestore();
      attach.mockRestore();
    }
  });

  it("ignores an explicit request for a detached terminal", async () => {
    const attached = mount(document.createElement("div"));
    attached.setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    attached.dispose();
    renderer.focus.mockClear();
    ghosttySessionActions(leafId).focus();
    expect(renderer.focus).not.toHaveBeenCalled();
  });

  it.each(["before", "during"])(
    "keeps Find focused if it opens %s PTY shutdown",
    async (when) => {
      const find = document.body.appendChild(document.createElement("input"));
      try {
        mount(document.createElement("div")).setPresentation(true, true);
        expect(await whenGhosttySessionReady(leafId)).toBe(true);
        renderer.focus.mockClear();

        if (when === "before") find.focus();
        const retry = ghosttySessionActions(leafId).retry();
        expect(close).toHaveBeenCalledOnce();
        if (when === "during") find.focus();
        await retry;
        expect(openPty).toHaveBeenCalledTimes(2);
        expect(await whenGhosttySessionReady(leafId)).toBe(true);
        expect(renderer.focus).not.toHaveBeenCalled();
      } finally {
        find.remove();
      }
    },
  );

  it("starts just one replacement terminal when Retry is pressed twice", async () => {
    mount(document.createElement("div")).setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    renderer.focus.mockClear();
    const actions = ghosttySessionActions(leafId);
    await Promise.all([actions.retry(), actions.retry()]);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    expect(close).toHaveBeenCalledOnce();
    expect(openPty).toHaveBeenCalledTimes(2);
    expect(renderer.focus).toHaveBeenCalledOnce();
  });

  it("can take focus back from the button that started Retry", async () => {
    const retry = document.body.appendChild(document.createElement("button"));
    try {
      mount(document.createElement("div")).setPresentation(true, true);
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      renderer.focus.mockClear();
      retry.focus();
      const actions = ghosttySessionActions(leafId);
      let pending: Promise<void> | undefined;
      retry.addEventListener("click", (event) => {
        pending = actions.retry(event);
      });
      retry.click();
      await pending;
      expect(openPty).toHaveBeenCalledTimes(2);
      expect(renderer.focus).toHaveBeenCalledOnce();
    } finally {
      retry.remove();
    }
  });

  it("does not restart a terminal closed during Retry", async () => {
    mount(document.createElement("div")).setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    const retry = ghosttySessionActions(leafId).retry();
    disposeGhosttySession(leafId);
    await retry;
    expect(native).toHaveBeenCalledOnce();
    expect(openPty).toHaveBeenCalledOnce();
  });

  it("keeps a failed close visible across a remount until Retry succeeds", async () => {
    const onError = vi.fn();
    const pane = mount(document.createElement("div"), { onError });
    pane.setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    close.mockRejectedValueOnce(new Error("Cannot close PTY"));
    const actions = ghosttySessionActions(leafId);
    await actions.retry();
    expect(onError).toHaveBeenLastCalledWith({
      kind: "startup",
      message: "Cannot close PTY",
    });
    expect(openPty).toHaveBeenCalledOnce();

    pane.dispose();
    const onRemount = vi.fn();
    mount(document.createElement("div"), {
      onError: onRemount,
    }).setPresentation(true, true);
    expect(onRemount).toHaveBeenLastCalledWith({
      kind: "startup",
      message: "Cannot close PTY",
    });
    await actions.retry();
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    expect(onRemount).toHaveBeenLastCalledWith(null);
    expect(close).toHaveBeenCalledTimes(2);
    expect(openPty).toHaveBeenCalledTimes(2);
  });

  it("does not interrupt typing in search when a block command finishes", async () => {
    const attach = vi
      .spyOn(GhosttyBlockSession.prototype, "attach")
      .mockResolvedValue();
    const input = vi
      .spyOn(renderer, "inputElement")
      .mockReturnValue(document.createElement("textarea"));
    const find = document.body.appendChild(document.createElement("input"));
    try {
      mount(document.createElement("div"), {}, true).setPresentation(
        true,
        true,
      );
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      const blocks = ghosttyBlocks(leafId);
      if (!blocks?.modeEffect) throw new Error("Missing block input switch");
      const mode = vi.spyOn(blocks, "getMode");
      mode.mockReturnValue("running");
      blocks.modeEffect();
      const focus = vi.fn();
      blocks.focus = focus;
      find.focus();
      mode.mockReturnValue("prompt");
      blocks.modeEffect();
      expect(focus).not.toHaveBeenCalled();
      renderer.focus.mockClear();
      mode.mockReturnValue("running");
      blocks.modeEffect();
      expect(renderer.focus).not.toHaveBeenCalled();
      find.blur();
      mode.mockReturnValue("prompt");
      blocks.modeEffect();
      expect(focus).toHaveBeenCalledOnce();
      mode.mockRestore();
    } finally {
      find.remove();
      input.mockRestore();
      attach.mockRestore();
    }
  });

  it("drops pending pastes when input switches between a CLI and the block prompt", async () => {
    const attach = vi
      .spyOn(GhosttyBlockSession.prototype, "attach")
      .mockResolvedValue();
    const input = vi
      .spyOn(renderer, "inputElement")
      .mockReturnValue(document.createElement("textarea"));
    try {
      mount(document.createElement("div"), {}, true).setPresentation(
        true,
        false,
      );
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      const blocks = ghosttyBlocks(leafId);
      if (!blocks?.modeEffect) throw new Error("Missing block input switch");
      const mode = vi.spyOn(blocks, "getMode");
      mode.mockReturnValue("running");
      blocks.modeEffect();
      expect(cancelPendingPastes).not.toHaveBeenCalled();
      mode.mockReturnValue("prompt");
      blocks.modeEffect();
      blocks.modeEffect();
      expect(cancelPendingPastes).toHaveBeenCalledOnce();
      mode.mockReturnValue("running");
      blocks.modeEffect();
      mode.mockRestore();
      expect(cancelPendingPastes).toHaveBeenCalledTimes(2);
    } finally {
      input.mockRestore();
      attach.mockRestore();
    }
  });

  it("prepares the block model before opening a block PTY", async () => {
    const attach = vi
      .spyOn(GhosttyBlockSession.prototype, "attach")
      .mockResolvedValue();
    try {
      mount(document.createElement("div"), {}, true);
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      expect(attach).toHaveBeenCalledWith(core.model, expect.any(Function));
      expect(openPty.mock.calls[0][4]).toBe(true);
      expect(ghosttyBlocks(leafId)).toBeDefined();
      disposeGhosttySession(leafId);
      expect(ghosttyBlocks(leafId)).toBeUndefined();
    } finally {
      attach.mockRestore();
    }
  });

  it("does not register block state when a loading block pane closes", async () => {
    mount(document.createElement("div"), {}, true);
    const ready = whenGhosttySessionReady(leafId);
    disposeGhosttySession(leafId);
    await ready;
    expect(ghosttyBlocks(leafId)).toBeUndefined();
    expect(openPty).not.toHaveBeenCalled();
  });

  it("reattaches the native PTY and renderer across an unmount and remount", async () => {
    const firstHost = document.createElement("div");
    const first = mount(firstHost);
    first.setPresentation(true, false);

    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    expect(native).toHaveBeenCalledTimes(1);
    expect(openPty).toHaveBeenCalledOnce();
    expect(openPty.mock.calls[0][6]).toEqual({ leafId, tabId });
    expect(renderer.attach).toHaveBeenLastCalledWith(firstHost);

    first.setPresentation(false, false);
    expect(renderer.setVisible).toHaveBeenLastCalledWith(false);
    expect(core.setPaneVisible).toHaveBeenLastCalledWith(false);
    expect(renderer.detach).toHaveBeenCalledOnce();
    expect(renderer.dispose).not.toHaveBeenCalled();
    first.setPresentation(true, false);
    expect(renderer.attach).toHaveBeenLastCalledWith(firstHost);
    expect(renderer.setVisible).toHaveBeenLastCalledWith(true);

    first.dispose();
    expect(renderer.setVisible).toHaveBeenLastCalledWith(false);
    expect(renderer.detach).toHaveBeenCalledTimes(2);
    expect(ghosttyPtyIdForLeaf(leafId)).toBe(7);
    expect(close).not.toHaveBeenCalled();

    const nextHost = document.createElement("div");
    mount(nextHost).setPresentation(true, false);
    expect(renderer.attach).toHaveBeenLastCalledWith(nextHost);
    expect(core.setPaneVisible).toHaveBeenLastCalledWith(true);
    expect(refresh).toHaveBeenCalled();
    expect(openPty).toHaveBeenCalledOnce();
    expect(disposeGhosttySession(leafId)).toBe(true);
    expect(renderer.dispose).toHaveBeenCalledOnce();
    expect(close).toHaveBeenCalledOnce();
  });

  it("uses the adapted core when native model initialization fails", async () => {
    native.mockRejectedValueOnce(new Error("unavailable"));
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const attached = mount(document.createElement("div"));
      attached.setPresentation(true, false);
      expect(await whenGhosttySessionReady(leafId)).toBe(true);
      expect(native).toHaveBeenCalledOnce();
      expect(adapted).toHaveBeenCalledOnce();
      expect(openPty).toHaveBeenCalledOnce();
    } finally {
      warn.mockRestore();
    }
  });
});

it("keeps a native selection and a later prompt copy in request order", async () => {
  mount(document.createElement("div")).setPresentation(true, true);
  expect(await whenGhosttySessionReady(leafId)).toBe(true);
  let contents = "old";
  clipboard.readText.mockImplementation(async () => contents);
  clipboard.writeText.mockImplementation(async (text) => {
    contents = text;
  });
  let finish!: (value: string) => void;
  renderer.getSelectionAsync.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  vi.stubGlobal("isTauri", true);
  try {
    expect(clipboard.onCopy()).toBe(true);
    expect(hasPendingTerminalCopy()).toBe(true);
    const paste = readTerminalClipboard();
    const prompt = writeTerminalClipboard("prompt");
    const nextPaste = readTerminalClipboard();
    finish("full selection");
    await expect(paste).resolves.toBe("full selection");
    await prompt;
    await expect(nextPaste).resolves.toBe("prompt");
    expect(clipboard.writeText.mock.calls).toEqual([
      ["full selection"],
      ["prompt"],
    ]);
    expect(contents).toBe("prompt");
    expect(hasPendingTerminalCopy()).toBe(false);
    expect(clipboard.failed).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
  }
});

it.each(["rejected", "incomplete"])(
  "reports a %s selection without pasting stale text",
  async (failure) => {
    mount(document.createElement("div")).setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    vi.stubGlobal("isTauri", true);
    try {
      if (failure === "rejected")
        renderer.getSelectionAsync.mockRejectedValueOnce(new Error("closed"));
      else renderer.getSelectionAsync.mockResolvedValueOnce("");
      expect(clipboard.onCopy()).toBe(true);
      await expect(readTerminalClipboard()).resolves.toBeNull();
      expect(clipboard.writeText).not.toHaveBeenCalled();
      expect(clipboard.readText).not.toHaveBeenCalled();
      expect(clipboard.failed).toHaveBeenCalledOnce();
    } finally {
      vi.unstubAllGlobals();
    }
  },
);

it("releases a late PTY and ignores callbacks after the leaf has closed", async () => {
  let resolvePty!: (pty: Awaited<ReturnType<typeof openPty>>) => void;
  openPty.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        resolvePty = resolve;
      }),
  );
  const onExit = vi.fn();
  const onError = vi.fn();
  const attached = mount(document.createElement("div"), { onExit, onError });
  attached.setPresentation(true, false);
  const ready = whenGhosttySessionReady(leafId);
  await vi.waitFor(() => expect(openPty).toHaveBeenCalledOnce());
  const handlers = openPty.mock.calls[0][2];

  expect(disposeGhosttySession(leafId)).toBe(true);
  expect(writeToGhosttySession(leafId, "closed")).toBe(false);
  expect(ghosttyPtyIdForLeaf(leafId)).toBeNull();
  handlers.onExit?.(0);
  await handlers.onData(Uint8Array.of(65));
  attached.setPresentation(true, true);
  attached.dispose();

  resolvePty({
    id: 8,
    write: async () => {},
    resize: async () => {},
    setColors: async () => {},
    close,
  });
  expect(await ready).toBe(false);
  expect(close).toHaveBeenCalledOnce();
  expect(renderer.dispose).toHaveBeenCalledOnce();
  expect(core.model.dispose).toHaveBeenCalledOnce();
  expect(onExit).not.toHaveBeenCalled();
  expect(onError.mock.calls).toEqual([[null]]);
  expect(renderer.attach).toHaveBeenCalledOnce();
});

it("disposes a renderer returned after leaf closure without disposing its model twice", async () => {
  let resolveRenderer!: (surface: typeof renderer) => void;
  createRenderer.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        resolveRenderer = resolve;
      }),
  );
  mount(document.createElement("div")).setPresentation(true, false);
  const ready = whenGhosttySessionReady(leafId);
  await vi.waitFor(() => expect(createRenderer).toHaveBeenCalledOnce());

  expect(disposeGhosttySession(leafId)).toBe(true);
  resolveRenderer(renderer);
  expect(await ready).toBe(false);
  expect(renderer.dispose).toHaveBeenCalledOnce();
  expect(core.model.dispose).toHaveBeenCalledOnce();
  expect(openPty).not.toHaveBeenCalled();
  expect(renderer.attach).not.toHaveBeenCalled();
});

it("publishes the search controller once when startup falls back to WebGL", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  try {
    const onSearchReady = vi.fn();
    renderer.attach.mockImplementationOnce(() => {
      throw new Error("WebGPU attachment failed");
    });
    fallback.attach.mockImplementationOnce(() => {});
    mount(document.createElement("div"), { onSearchReady }).setPresentation(
      true,
      false,
    );
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    expect(fallback.attach).toHaveBeenCalledOnce();
    expect(onSearchReady).toHaveBeenCalledExactlyOnceWith(search);
    expect(openPty).toHaveBeenCalledOnce();
  } finally {
    warn.mockRestore();
  }
});

it("reports both failed surfaces at startup without opening a PTY", async () => {
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const onError = vi.fn();
    renderer.attach.mockImplementationOnce(() => {
      throw new Error("WebGPU attachment failed");
    });
    mount(document.createElement("div"), { onError }).setPresentation(
      true,
      true,
    );
    expect(await whenGhosttySessionReady(leafId)).toBe(false);
    expect(onError).toHaveBeenLastCalledWith({
      kind: "startup",
      message: expect.stringMatching(
        /WebGPU attachment failed.*WebGL attachment failed/,
      ),
    });
    expect(openPty).not.toHaveBeenCalled();
    expect(fallback.dispose).toHaveBeenCalledOnce();
    expect(renderer.dispose).toHaveBeenCalledOnce();
  } finally {
    log.mockRestore();
  }
});

it("keeps the original renderer, search and PTY when live WebGL replacement fails", async () => {
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const onError = vi.fn();
    mount(document.createElement("div"), { onError }).setPresentation(
      true,
      false,
    );
    expect(await whenGhosttySessionReady(leafId)).toBe(true);

    createRenderer.mock.calls[0][0].onError(
      new Error("WebGPU device unavailable"),
    );
    await vi.waitFor(() =>
      expect(onError).toHaveBeenLastCalledWith({
        kind: "renderer",
        message: expect.stringContaining("WebGL attachment failed"),
      }),
    );

    expect(fallback.dispose).toHaveBeenCalledOnce();
    expect(renderer.dispose).not.toHaveBeenCalled();
    expect(ghosttyBackendForLeaf(leafId)).toBe("ghostty-webgpu");
    expect([...ghosttySessionsForDiagnostics()][0]?.surface).toBe(renderer);
    expect(core.model.dispose).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
    expect(ghosttyPtyIdForLeaf(leafId)).toBe(7);
    expect(search.snapshot).toHaveBeenCalledOnce();
    expect(search.suspend).toHaveBeenCalledOnce();
    expect(search.resume).toHaveBeenCalledOnce();
  } finally {
    log.mockRestore();
  }
});

it("drops a history write when its leaf loses focus before the prompt guard runs", async () => {
  const guard = vi.spyOn(promptInjection, "writeAtShellPrompt");
  try {
    mount(document.createElement("div")).setPresentation(true, true);
    expect(await whenGhosttySessionReady(leafId)).toBe(true);
    let focused = true;
    const recall = ghosttySessionActions(leafId).writeAtPrompt(
      "git status",
      () => focused,
    );
    focused = false;
    expect(await recall).toBe(false);
    expect(guard).not.toHaveBeenCalled();
  } finally {
    guard.mockRestore();
  }
});

it("types dictated words into a pane that is out of sight and leaves the keyboard alone", async () => {
  expect(typeIntoGhosttySession(leafId, "hello ")).toBe(false);
  mount(document.createElement("div")).setPresentation(false, false);
  expect(await whenGhosttySessionReady(leafId)).toBe(true);
  renderer.focus.mockClear();
  paste.mockClear();
  expect(typeIntoGhosttySession(leafId, "hello ")).toBe(true);
  core.model.modes.mockReturnValueOnce({
    bracketedPaste: false,
    alternateScreen: false,
  });
  expect(typeIntoGhosttySession(leafId, "shell ")).toBe(true);
  core.model.modes.mockReturnValueOnce({
    bracketedPaste: false,
    alternateScreen: true,
  });
  expect(typeIntoGhosttySession(leafId, "less ")).toBe(false);
  expect(paste.mock.calls).toEqual([["hello "], ["shell "]]);
  expect(renderer.focus).not.toHaveBeenCalled();
});
