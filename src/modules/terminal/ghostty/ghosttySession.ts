import { ensureMonoFontsLoaded } from "@/lib/fonts";
import type { TerminalBackendKind } from "@/modules/terminal/backend/contracts";
import {
  selectedTerminalCore,
  type TerminalCoreKind,
} from "@/modules/terminal/backend/selection";
import {
  disposeGhosttyBlocks,
  ensureGhosttyBlocks,
  ghosttyBlocks,
} from "@/modules/terminal/ghostty/ghosttyBlockSessions";
import { loadSessionRenderer } from "@/modules/terminal/ghostty/loadSessionRenderer";
import { initializeSessionGeneration as startSessionInitialization } from "@/modules/terminal/ghostty/sessionInitialization";
import { LatestClipboardWrite } from "@/modules/terminal/lib/LatestClipboardWrite";
import {
  forgetLeafPresentation,
  setLeafPresentation,
} from "@/modules/terminal/lib/ptyPresentation";
import { PtyResizeDelivery } from "@/modules/terminal/lib/ptyResizeDelivery";
import type { TerminalSearchController } from "@/modules/terminal/search/TerminalSearchController";
import { invoke } from "@tauri-apps/api/core";
import type {
  createPtyBridge,
  PtyHandlers,
  PtySession,
} from "../lib/ptyBridge";
import { writeTerminalClipboard } from "../lib/terminalClipboard";
import { loadAdaptedCore } from "./adaptedCore";
import { GhosttySemanticEventRouter } from "./core/GhosttySemanticEventRouter";
import type { TerminalLinkHit } from "./core/terminalLinks";
import type {
  GhosttyTerminalModelApi,
  GhosttyTerminalModelOptions,
} from "./GhosttyTerminalModel";
import {
  fontSpecKey,
  measureTerminalFont,
  readTerminalGpuTheme,
  rgbToInt,
  type TerminalFontSpec,
} from "./gpu/terminalVisuals";
import { getWebGpuTerminalRuntime } from "./gpu/WebGpuTerminalRuntime";
import { WebGpuTerminalSurface } from "./gpu/WebGpuTerminalSurface";
import {
  initializeTerminalCore,
  NativeTerminalInitializationError,
} from "./initializeTerminalCore";
import { GhosttyInputController } from "./input/GhosttyInputController";
import type { MacOptionAsAlt } from "./input/macOptionAsAlt";
import {
  encodeTerminalSubmission,
  enqueueTerminalInput,
} from "./input/terminalInputEncoding";
import type {
  WebGlTerminalSurface,
  WebGlTerminalSurfaceOptions,
} from "./webgl/WebGlTerminalSurface";

export type GhosttyBackend = Extract<TerminalBackendKind, `ghostty-${string}`>;
type GhosttySurface = WebGpuTerminalSurface | WebGlTerminalSurface;
type GhosttySurfaceBaseOptions = Omit<WebGlTerminalSurfaceOptions, "onError">;
export type GhosttySessionFailure = {
  kind: "startup" | "renderer";
  message: string;
};

const DEFAULT_COLS = 80;
const DEFAULT_ROWS = 24;
const MAX_PENDING_INPUT_BYTES = 256 * 1024;
const MAX_WRITE_BATCH_BYTES = 64 * 1024;

type Callbacks = {
  onModel?: (model: GhosttyTerminalModelApi | null) => void;
  onError?: (error: GhosttySessionFailure | null) => void;
  onSearchReady?: (search: TerminalSearchController) => void;
  onExit?: (code: number) => void;
  onCwd?: (cwd: string) => void;
};

export type GhosttySession = {
  readonly leafId: number;
  readonly backend: GhosttyBackend;
  services: GhosttySessionServices;
  tabId: number | undefined;
  nativeInitFailed: boolean;
  initialCwd: string | undefined;
  lastCwd: string | null;
  model: GhosttyTerminalModelApi | null;
  setPaneVisible?: TerminalCoreSession["setPaneVisible"];
  surface: GhosttySurface | null;
  surfaceOptions: GhosttySurfaceBaseOptions | null;
  input: GhosttyInputController | null;
  cancelFocusRetry: (() => void) | null;
  pty: PtySession | null;
  ptyResize: PtyResizeDelivery;
  writer: BoundedPtyWriter;
  container: HTMLDivElement | null;
  callbacks: Callbacks;
  visible: boolean;
  focused: boolean;
  startupError: string | null;
  rendererError: string | null;
  shellExited: boolean;
  /** OSC 133 has been seen, so `commandRunning` can be trusted. */
  promptIntegrated: boolean;
  commandRunning: boolean;
  /** The shell's prompts say whether a command started. */
  commandTracked: boolean;
  disposed: boolean;
  generation: number;
  initializing: Promise<void> | null;
  startup: GhosttyStartupTimings;
  font: TerminalFontSpec;
};

type GhosttyStartupTimings = {
  startedAt: number;
  fontsReadyMs: number | null;
  coreReadyMs: number | null;
  gpuReadyMs: number | null;
  modelReadyMs: number | null;
  surfaceReadyMs: number | null;
  ptyReadyMs: number | null;
  firstOutputMs: number | null;
  firstFrameMs: number | null;
  firstPromptMs: number | null;
};

const sessions = new Map<number, GhosttySession>();
const textEncoder = new TextEncoder();
const oscClipboard = new LatestClipboardWrite(writeTerminalClipboard);

export type TerminalCoreSession = {
  model: GhosttyTerminalModelApi;
  setPaneVisible?(visible: boolean): boolean;
  connectOutput?: PtyHandlers["native"];
  flushFit?(): void;
};

export type GhosttySessionPreferences = {
  terminalCursorBlink: GhosttySurfaceBaseOptions["cursorBlink"];
  terminalCursorStyle: GhosttySurfaceBaseOptions["cursorStyle"];
  terminalScrollback: number;
  terminalShell: string;
  terminalScrollSpeed: number;
  terminalMacOptionAsAlt: MacOptionAsAlt;
};

export type GhosttySessionServices = {
  getPreferences(): GhosttySessionPreferences;
  openPty: ReturnType<typeof createPtyBridge>;
  isAgentActive(ptyId: number): boolean;
  activateLink(
    link: TerminalLinkHit,
    context: {
      leafId: number;
      cwd: string | null;
      isCurrent: () => boolean;
      focus: () => void;
    },
  ): void;
};

type Attachment = {
  leafId: number;
  tabId?: number;
  backend: GhosttyBackend;
  container: HTMLDivElement | null;
  initialCwd?: string;
  blocks: boolean;
  callbacks: Callbacks;
  font: TerminalFontSpec;
  services: GhosttySessionServices;
};

export function mountGhosttySession(options: Attachment) {
  const {
    leafId,
    backend,
    initialCwd,
    font,
    services,
    blocks,
    container,
    callbacks,
  } = options;
  const session = ensureSession(leafId, backend, services, initialCwd, font);
  session.services = services;
  session.tabId = options.tabId;
  if (blocks) ensureGhosttyBlocks(leafId);
  session.container = container;
  session.callbacks = callbacks;
  callbacks.onModel?.(session.model);
  callbacks.onError?.(sessionFailure(session));
  if (session.surface) {
    callbacks.onSearchReady?.(session.surface.searchController());
  }
  if (session.lastCwd !== null) callbacks.onCwd?.(session.lastCwd);
  void initializeSession(session);
  void updateSessionFont(session, font);

  const isAttached = () => !session.disposed && session.callbacks === callbacks;
  let presented = false;
  return {
    setFont(next: TerminalFontSpec) {
      if (isAttached()) void updateSessionFont(session, next);
    },
    setPresentation(visible: boolean, focused: boolean) {
      if (!isAttached()) return;
      if (
        presented &&
        visible === session.visible &&
        focused === session.focused
      )
        return;
      presented = true;
      updatePresentation(session, visible, focused);
    },
    setCursorOptions(
      cursorBlink: GhosttySessionPreferences["terminalCursorBlink"],
      cursorStyle: GhosttySessionPreferences["terminalCursorStyle"],
    ) {
      if (isAttached()) updateCursorOptions(session, cursorBlink, cursorStyle);
    },
    dispose() {
      if (!isAttached()) return;
      updatePresentation(session, false, false);
      session.container = null;
      session.callbacks =
        options.tabId === undefined
          ? {}
          : { onCwd: callbacks.onCwd, onExit: callbacks.onExit };
    },
  };
}

export function ghosttyBackendForLeaf(
  leafId: number,
): GhosttyBackend | undefined {
  return sessions.get(leafId)?.backend;
}

function updateCursorOptions(
  session: GhosttySession,
  cursorBlink: GhosttySessionPreferences["terminalCursorBlink"],
  cursorStyle: GhosttySessionPreferences["terminalCursorStyle"],
): void {
  const options = session.surfaceOptions;
  if (
    !options ||
    (options.cursorBlink === cursorBlink && options.cursorStyle === cursorStyle)
  )
    return;
  session.surface?.setCursorOptions(cursorBlink, cursorStyle);
  session.surfaceOptions = { ...options, cursorBlink, cursorStyle };
}

function updatePresentation(
  session: GhosttySession,
  visible: boolean,
  focused: boolean,
) {
  const { leafId } = session;
  session.visible = visible;
  session.focused = focused;
  if (!visible || !focused) session.cancelFocusRetry?.();
  setLeafPresentation(leafId, visible, focused);
  if (!session.shellExited && session.setPaneVisible?.(visible) && visible)
    session.pty?.requestNativeRefresh?.();
  ghosttyBlocks(leafId)?.setVisible(visible);
  const surface = session.surface;
  if (!surface || session.rendererError) return;
  if (visible && session.container) {
    try {
      attachGhosttySurface(session, surface);
    } catch (error) {
      reportRendererFailure(session, toError(error));
    }
  } else {
    surface.setVisible(false);
    surface.detach();
  }
}

export function ghosttySessionActions(leafId: number) {
  return {
    write(data: string) {
      writeToGhosttySession(leafId, data);
    },
    async writeAtPrompt(data: string) {
      const session = sessions.get(leafId);
      const pty = session?.pty;
      if (!session || !pty) return false;
      const { writeAtShellPrompt } = await import("../lib/promptInjection");
      if (sessions.get(leafId) !== session || session.pty !== pty) return false;
      return writeAtShellPrompt(session, data, () =>
        session.services.isAgentActive(pty.id),
      );
    },
    focus: () => focusGhosttySession(leafId),
    getBuffer(maxLines = 200) {
      return sessions.get(leafId)?.model?.readText(maxLines) ?? null;
    },
    async getBufferAsync(maxLines = 200) {
      const model = sessions.get(leafId)?.model;
      if (!model) return null;
      const text = await (model.readTextAsync?.(maxLines) ??
        model.readText(maxLines));
      return sessions.get(leafId)?.model === model ? text : null;
    },
    getSelection: () => ghosttySelectionForLeaf(leafId),
    applyTheme() {
      const session = sessions.get(leafId);
      if (session) applyThemeToSession(session);
    },
    retry() {
      const session = sessions.get(leafId);
      if (!session) return;
      if (session.rendererError) {
        void recoverGhosttyRenderer(session, session.generation);
        return;
      }
      void respawnGhosttySession(leafId).catch((error: unknown) => {
        if (sessions.get(leafId) !== session) return;
        session.callbacks.onError?.({
          kind: "startup",
          message: toError(error).message,
        });
      });
    },
  };
}

function applyThemeToSession(session: GhosttySession): void {
  if (!session.model || !session.surface) return;
  const theme = readTerminalGpuTheme();
  session.model.setColors(
    rgbToInt(theme.foreground),
    rgbToInt(theme.background),
    rgbToInt(theme.cursor),
    theme.palette.map(rgbToInt),
  );
  session.surface.setTheme(theme);
  void session.pty?.setColors(theme).catch(() => {});
  if (session.surfaceOptions)
    session.surfaceOptions = { ...session.surfaceOptions, theme };
}

export function hasGhosttySession(leafId: number): boolean {
  return sessions.has(leafId);
}

export function writeToGhosttySession(leafId: number, data: string): boolean {
  const session = sessions.get(leafId);
  if (!session || session.shellExited || session.disposed) return false;
  return enqueueTerminalInput(session, textEncoder.encode(data));
}

export function submitToGhosttySession(leafId: number, text: string): boolean {
  const session = sessions.get(leafId);
  if (!session || session.shellExited || session.disposed) return false;
  const accepted = session.model?.nativeInput
    ? session.model.nativeInput({ kind: "submit", text })
    : enqueueTerminalInput(
        session,
        textEncoder.encode(
          encodeTerminalSubmission(
            text,
            session.model?.modes().bracketedPaste ?? false,
          ),
        ),
      );
  if (accepted) {
    session.commandTracked = false;
    const blocks = ghosttyBlocks(leafId);
    if (blocks) {
      blocks.everSubmitted = true;
      blocks.controller?.submitted(text);
      blocks.changed();
    }
  }
  return accepted;
}

export function interruptGhosttySession(leafId: number): boolean {
  const session = sessions.get(leafId);
  return session?.writer.enqueue(Uint8Array.of(3)) ?? false;
}

export function clearGhosttySession(leafId: number): boolean {
  const session = sessions.get(leafId);
  if (!session?.model || session.disposed) return false;
  ghosttyBlocks(leafId)?.controller?.clear();
  session.model.clear();
  focusGhosttySession(leafId);
  return true;
}

export function pasteIntoGhosttySession(leafId: number, text: string): boolean {
  const blocks = ghosttyBlocks(leafId);
  if (blocks?.getMode() === "prompt" && blocks.paste) {
    blocks.paste(text);
    return true;
  }
  const session = sessions.get(leafId);
  if (!session?.input) return false;
  session.input.paste(text);
  session.surface?.focus();
  return true;
}

export function ghosttySelectionForLeaf(leafId: number): string | null {
  return sessions.get(leafId)?.surface?.getSelection() ?? null;
}

export function ghosttyCwdForLeaf(leafId: number): string | null {
  return sessions.get(leafId)?.lastCwd ?? null;
}

export function ghosttyFocusedLeaf(): number | null {
  for (const [leafId, session] of sessions) {
    if (session.visible && session.focused) return leafId;
  }
  return null;
}

export async function whenGhosttySessionReady(
  leafId: number,
): Promise<boolean> {
  const session = sessions.get(leafId);
  if (!session) return false;
  await session.initializing;
  return (
    !!session.pty &&
    !!session.model &&
    !session.startupError &&
    !session.disposed
  );
}

export function ghosttyPtyIdForLeaf(leafId: number): number | null {
  return sessions.get(leafId)?.pty?.id ?? null;
}

export function ghosttyLeafIdForPty(ptyId: number): number | null {
  for (const [leafId, session] of sessions) {
    if (session.pty?.id === ptyId) return leafId;
  }
  return null;
}

export async function ghosttyLeafHasForegroundProcess(
  leafId: number,
): Promise<boolean> {
  const session = sessions.get(leafId);
  if (!session?.pty || session.shellExited) return false;
  try {
    return await invoke<boolean>("pty_has_foreground_process", {
      id: session.pty.id,
    });
  } catch (error) {
    console.error(
      "[terax] Ghostty pty_has_foreground_process failed for leaf",
      leafId,
      error,
    );
    return false;
  }
}

export function disposeGhosttySession(leafId: number): boolean {
  const session = sessions.get(leafId);
  if (!session) return false;
  session.disposed = true;
  session.generation += 1;
  session.cancelFocusRetry?.();
  session.input?.dispose();
  session.surface?.dispose();
  disposeGhosttyBlocks(leafId);
  session.model?.dispose();
  session.ptyResize.reset();
  session.writer.dispose();
  void session.pty?.close();
  session.pty = null;
  sessions.delete(leafId);
  forgetLeafPresentation(leafId);
  return true;
}

async function respawnGhosttySession(
  leafId: number,
  cwd?: string,
): Promise<boolean> {
  const session = sessions.get(leafId);
  if (!session || session.disposed) return false;
  session.generation += 1;
  session.writer.detach();
  disposeSessionPresentation(session);
  await session.pty?.close();
  session.pty = null;
  session.shellExited = false;
  session.promptIntegrated = false;
  session.commandRunning = false;
  session.commandTracked = false;
  session.lastCwd = null;
  session.initialCwd = cwd ?? session.initialCwd;
  session.startupError = null;
  session.rendererError = null;
  session.callbacks.onError?.(null);
  session.initializing = null;
  await initializeSession(session);
  return true;
}

function disposeSessionPresentation(session: GhosttySession): void {
  session.cancelFocusRetry?.();
  session.input?.dispose();
  session.input = null;
  session.surface?.dispose();
  session.surface = null;
  session.surfaceOptions = null;
  ghosttyBlocks(session.leafId)?.detach();
  session.model?.dispose();
  session.model = null;
  session.setPaneVisible = undefined;
  session.callbacks.onModel?.(null);
  session.ptyResize.reset();
  session.writer.clear();
}

/** Live sessions, for the lazily loaded diagnostics (`sessionDiagnostics.ts`). */
export function ghosttySessionsForDiagnostics() {
  return sessions.values();
}

function ensureSession(
  leafId: number,
  backend: GhosttyBackend,
  services: GhosttySessionServices,
  initialCwd: string | undefined,
  font: TerminalFontSpec,
): GhosttySession {
  const existing = sessions.get(leafId);
  if (existing) {
    if (existing.backend !== backend) {
      throw new Error(
        `Ghostty backend changed for live leaf ${leafId}; reload is required`,
      );
    }
    return existing;
  }
  const ptyResize = new PtyResizeDelivery((cols, rows) => {
    const pty = sessions.get(leafId)?.pty;
    if (!pty) return false;
    void pty.resize(cols, rows);
    return true;
  });
  const session: GhosttySession = {
    leafId,
    backend,
    services,
    tabId: undefined,
    nativeInitFailed: false,
    initialCwd,
    lastCwd: null,
    model: null,
    surface: null,
    surfaceOptions: null,
    input: null,
    cancelFocusRetry: null,
    pty: null,
    ptyResize,
    writer: new BoundedPtyWriter((error) => {
      console.error("[terax] Ghostty PTY write failed:", error);
    }),
    container: null,
    callbacks: {},
    visible: false,
    focused: false,
    startupError: null,
    rendererError: null,
    shellExited: false,
    promptIntegrated: false,
    commandRunning: false,
    commandTracked: false,
    disposed: false,
    generation: 0,
    initializing: null,
    startup: createStartupTimings(),
    font,
  };
  sessions.set(leafId, session);
  return session;
}

function initializeSession(session: GhosttySession): Promise<void> {
  return startSessionInitialization(
    session,
    (generation) =>
      initializeTerminalCore(
        session.nativeInitFailed ? "adapted" : selectedTerminalCore(),
        (kind) => initializeSessionGeneration(session, generation, kind),
        () => !session.disposed && generation === session.generation,
        (error) => {
          session.nativeInitFailed = true;
          disposeSessionPresentation(session);
          session.rendererError = null;
          session.callbacks.onError?.(null);
          console.warn(
            `[terax] Native terminal initialization failed for pane ${session.leafId}; using adapted WASM:`,
            error.message,
          );
        },
      ),
    (error) => {
      session.cancelFocusRetry?.();
      session.shellExited = session.pty === null;
      if (!session.pty) disposeSessionPresentation(session);
      session.startupError = toError(error).message;
      console.error("[terax] Ghostty session initialization failed:", error);
      session.callbacks.onError?.(sessionFailure(session));
    },
  );
}

async function initializeSessionGeneration(
  session: GhosttySession,
  generation: number,
  core: TerminalCoreKind,
): Promise<void> {
  const preferences = session.services.getPreferences();
  const startup = createStartupTimings();
  session.startup = startup;
  const alive = () => !session.disposed && generation === session.generation;
  const mark = (key: keyof Omit<GhosttyStartupTimings, "startedAt">) => {
    if (alive() && startup[key] === null) {
      startup[key] = performance.now() - startup.startedAt;
    }
  };
  const theme = readTerminalGpuTheme();
  const coreReady = (
    core === "native"
      ? import("./core/nativeSession")
          .then(({ createNativeSession }) => createNativeSession)
          .catch((error: unknown) => {
            throw new NativeTerminalInitializationError(error);
          })
      : loadAdaptedCore()
  ).then((createCore) => {
    mark("coreReadyMs");
    return createCore;
  });
  const metricsPromise = (async () => {
    await ensureMonoFontsLoaded();
    await document.fonts.ready;
    const initialFont = session.font;
    let metrics = await measureTerminalFont(initialFont);
    if (fontSpecKey(initialFont) !== fontSpecKey(session.font)) {
      metrics = await measureTerminalFont(session.font);
    }
    mark("fontsReadyMs");
    return metrics;
  })();
  let webGpuError: Error | null = null;
  const rendererPromise = (async () => {
    if (session.backend === "ghostty-webgpu") {
      try {
        await getWebGpuTerminalRuntime();
      } catch (error) {
        webGpuError = toError(error);
      }
    }
    mark("gpuReadyMs");
  })();
  const [metrics, createCore] = await Promise.all([
    metricsPromise,
    coreReady,
    rendererPromise,
  ]);
  if (!alive()) return;

  const semanticEvents = new GhosttySemanticEventRouter({
    onCwd: (cwd) => {
      if (session.lastCwd === cwd) return;
      session.lastCwd = cwd;
      session.callbacks.onCwd?.(cwd);
    },
    onClipboard: (text) => {
      oscClipboard.enqueue(text);
    },
    onOverflow: (dropped) => {
      console.warn(
        `[terax] Ghostty semantic event queue dropped ${dropped} event(s)`,
      );
    },
    onPromptEnd: (reportsCommandStart) => {
      session.commandTracked = reportsCommandStart;
    },
    onCommandState: (running) => {
      session.promptIntegrated = true;
      session.commandRunning = running;
      session.commandTracked = false;
      if (!running) mark("firstPromptMs");
    },
  });
  const modelOptions: GhosttyTerminalModelOptions = {
    backend: session.backend,
    cols: DEFAULT_COLS,
    rows: DEFAULT_ROWS,
    config: {
      scrollbackLimit: preferences.terminalScrollback,
      fgColor: rgbToInt(theme.foreground),
      bgColor: rgbToInt(theme.background),
      cursorColor: rgbToInt(theme.cursor),
      palette: theme.palette.map(rgbToInt),
      cursorStyle: preferences.terminalCursorStyle,
      cursorBlink: preferences.terminalCursorBlink,
    },
    onReply: (bytes) => {
      if (alive()) session.writer.enqueue(bytes);
    },
    onEvent: (event) => {
      if (!alive()) return;
      semanticEvents.handle(event);
      ghosttyBlocks(session.leafId)?.controller?.handle(
        event,
        session.lastCwd ?? session.initialCwd ?? "",
      );
    },
  };
  const recordOutput = () => {
    if (!alive()) return false;
    mark("firstOutputMs");
    return true;
  };
  let coreSession: TerminalCoreSession;
  try {
    coreSession = await createCore(session, modelOptions, recordOutput);
  } catch (error) {
    if (core === "native") {
      throw new NativeTerminalInitializationError(error);
    }
    throw error;
  }
  const { model, connectOutput, flushFit, setPaneVisible } = coreSession;
  if (!alive()) {
    model.dispose();
    return;
  }
  mark("modelReadyMs");
  session.model = model;
  session.setPaneVisible = setPaneVisible;
  setPaneVisible?.(session.visible);
  session.callbacks.onModel?.(model);
  if (!alive()) return;
  const blockSession = ghosttyBlocks(session.leafId);
  if (blockSession) {
    blockSession.cellHeight = () => session.surface?.cellSize().height ?? 0;
    // The shell/prompt input switch only depends on the block mode, so it runs
    // when the mode changes instead of after every PTY chunk.
    blockSession.modeEffect = () => applyBlockInputMode(session);
  }
  await blockSession?.attach(model, () => session.surface?.requestFrame());
  if (!alive()) return;

  const surfaceBaseOptions: GhosttySurfaceBaseOptions = {
    model,
    metrics,
    theme,
    cursorBlink: preferences.terminalCursorBlink,
    cursorStyle: preferences.terminalCursorStyle,
    onResize: (cols: number, rows: number) => {
      if (alive() && !connectOutput) session.ptyResize.send(cols, rows);
    },
    onFirstFrame: () => mark("firstFrameMs"),
    onFrame: () => {
      if (alive()) ghosttyBlocks(session.leafId)?.present();
    },
    onRequestFocus: () => {
      if (alive()) focusGhosttySession(session.leafId);
    },
    onOpenLink: (link) => {
      const isCurrent = () =>
        alive() && session.visible && sessions.get(session.leafId) === session;
      if (!isCurrent()) return;
      session.services.activateLink(link, {
        leafId: session.leafId,
        cwd: session.lastCwd ?? session.initialCwd ?? null,
        isCurrent,
        focus: () => {
          if (isCurrent()) focusGhosttySession(session.leafId);
        },
      });
    },
  };
  session.surfaceOptions = surfaceBaseOptions;
  let webGpuFallbackStarted = false;
  const webGpuSurfaceOptions = {
    ...surfaceBaseOptions,
    onError: (error: Error) => {
      logSurfaceError("ghostty-webgpu", error);
      if (webGpuFallbackStarted) return;
      webGpuFallbackStarted = true;
      queueMicrotask(() => {
        if (session.model === model)
          void recoverGhosttyRenderer(session, generation, error);
      });
    },
  };
  let surface: GhosttySurface | null = null;
  if (session.backend === "ghostty-webgpu" && !webGpuError) {
    try {
      surface = await WebGpuTerminalSurface.create(webGpuSurfaceOptions);
    } catch (error) {
      webGpuError = toError(error);
    }
  }
  if (!surface) {
    surface = await loadSessionRenderer(
      session,
      generation,
      () => import("@/modules/terminal/ghostty/webgl/WebGlTerminalSurface"),
      (renderer) =>
        createWebGlFallbackSurface(
          session,
          generation,
          surfaceBaseOptions,
          renderer.WebGlTerminalSurface,
        ),
    );
    if (!surface) return;
  }
  if (webGpuError) {
    console.warn(
      "[terax] WebGPU initialization failed; preserving the Ghostty session with WebGL:",
      webGpuError.message,
    );
  }
  if (!alive()) {
    surface.dispose();
    return;
  }
  mark("surfaceReadyMs");
  session.surface = surface;
  session.input = createGhosttyInput(session, model, surface);
  const latest = session.services.getPreferences();
  if (
    latest.terminalCursorBlink !== preferences.terminalCursorBlink ||
    latest.terminalCursorStyle !== preferences.terminalCursorStyle
  ) {
    session.surfaceOptions = surfaceBaseOptions;
    updateCursorOptions(
      session,
      latest.terminalCursorBlink,
      latest.terminalCursorStyle,
    );
  }
  if (fontSpecKey(metrics.font) !== fontSpecKey(session.font)) {
    await applySessionFont(session, session.font);
    if (!alive()) return;
  }

  if (session.visible && session.container) {
    try {
      attachGhosttySurface(session, surface);
    } catch (error) {
      if (surface.backend !== "ghostty-webgpu") throw error;
      try {
        surface = await replaceGhosttySurface(
          session,
          generation,
          session.surfaceOptions ?? surfaceBaseOptions,
        );
      } catch (fallbackError) {
        throw new Error(
          `WebGPU surface attachment failed (${toError(error).message}); WebGL fallback also failed (${toError(fallbackError).message})`,
        );
      }
      if (!surface) return;
      webGpuFallbackStarted = true;
      console.warn(
        "[terax] WebGPU surface attachment failed; preserved the Ghostty session with WebGL:",
        toError(error).message,
      );
    }
  }
  session.callbacks.onSearchReady?.(surface.searchController());

  const startCols = model.cols;
  const startRows = model.rows;
  const pty = await session.services.openPty(
    startCols,
    startRows,
    {
      native: connectOutput,
      onData: (bytes) => {
        if (recordOutput()) {
          model.write(bytes);
          ghosttyBlocks(session.leafId)?.changed();
        }
      },
      onExit: (code) => {
        if (!alive()) return;
        session.shellExited = true;
        session.cancelFocusRetry?.();
        session.writer.detach();
        session.writer.clear();
        session.pty = null;
        session.callbacks.onExit?.(code);
      },
    },
    session.initialCwd,
    !!ghosttyBlocks(session.leafId),
    preferences.terminalShell || undefined,
    session.tabId === undefined
      ? session.leafId
      : { leafId: session.leafId, tabId: session.tabId },
    theme,
  );
  if (!alive()) {
    await pty.close();
    return;
  }
  if (session.shellExited) {
    await pty.close();
    return;
  }
  mark("ptyReadyMs");
  session.pty = pty;
  flushFit?.();
  session.writer.attach(pty);
  if (
    !connectOutput &&
    (model.cols !== startCols || model.rows !== startRows)
  ) {
    session.ptyResize.send(model.cols, model.rows);
  }
  // The theme can change while fonts, WASM and the renderer load; a change
  // before the PTY was attached found no PTY to tell, so look again.
  if (JSON.stringify(readTerminalGpuTheme()) !== JSON.stringify(theme)) {
    applyThemeToSession(session);
  }
}

function createGhosttyInput(
  session: GhosttySession,
  model: GhosttyTerminalModelApi,
  surface: GhosttySurface,
): GhosttyInputController {
  const insertPromptText = (text: string): boolean => {
    const blocks = ghosttyBlocks(session.leafId);
    if (blocks?.getMode() !== "prompt" || !blocks.paste) return false;
    blocks.paste(text);
    return true;
  };
  return new GhosttyInputController({
    model,
    input: surface.inputElement(),
    pointerTarget: surface.eventTarget(),
    cellSize: () => ({
      width: surface.cellSize().width,
      height: surface.cellSize().height,
    }),
    gridShiftY: () => surface.gridShiftY(),
    scrollSpeed: () => session.services.getPreferences().terminalScrollSpeed,
    macOptionAsAlt: () =>
      session.services.getPreferences().terminalMacOptionAsAlt,
    onData: (bytes) => {
      if (
        ghosttyBlocks(session.leafId)?.getMode() === "prompt" &&
        !(bytes.length === 1 && bytes[0] === 3)
      )
        return;
      enqueueTerminalInput(session, bytes);
    },
    onKeyDown: (event) => {
      const blocks = ghosttyBlocks(session.leafId);
      return (
        blocks?.getMode() === "prompt" && (blocks.keyDown?.(event) ?? false)
      );
    },
    onText: insertPromptText,
    onPaste: insertPromptText,
    getSelection: () => surface.getSelection(),
    onCopy: () => {
      const nativeText =
        model.selectionTextAsync && surface.getSelectionAsync();
      if (nativeText) {
        void nativeText
          .then((text) => {
            if (text) return writeTerminalClipboard(text);
          })
          .catch(() => {});
        return true;
      }
      const text = surface.getSelection();
      if (!text) return false;
      void writeTerminalClipboard(text).catch(() => {});
      return true;
    },
  });
}

export function focusGhosttySession(leafId: number): void {
  const session = sessions.get(leafId);
  if (session) focusSessionSurface(session, session.surface);
}

function focusSessionSurface(
  session: GhosttySession,
  surface: GhosttySurface | null,
): void {
  const blocks = ghosttyBlocks(session.leafId);
  session.cancelFocusRetry?.();
  session.cancelFocusRetry = null;
  if (blocks?.getMode() === "prompt" && blocks.focus) {
    blocks.focus();
    return;
  }
  if (!surface) return;
  surface.focus();
  const input = surface.inputElement();
  if (document.activeElement === input) return;
  // A refused focus (a hidden layer, an activating window) is retried, from a
  // chunk that only loads when it happens.
  let cancel: (() => void) | undefined;
  let cancelled = false;
  const generation = session.generation;
  session.cancelFocusRetry = () => {
    cancelled = true;
    cancel?.();
  };
  void import("./input/focusRetry").then(({ focusUntilActive }) => {
    if (!cancelled)
      cancel = focusUntilActive(
        input,
        () => surface.focus(),
        () =>
          !cancelled &&
          session.focused &&
          session.visible &&
          !session.disposed &&
          !session.shellExited &&
          !session.rendererError &&
          session.container !== null &&
          session.generation === generation &&
          session.surface === surface &&
          sessions.get(session.leafId) === session,
      );
  });
}

function applyBlockInputMode(
  session: GhosttySession,
  surface = session.surface,
): void {
  const input = surface?.inputElement();
  const blocks = ghosttyBlocks(session.leafId);
  if (!input || !blocks) return;
  const prompt = blocks.getMode() === "prompt";
  const changed =
    input.getAttribute("data-terax-block-prompt") !== String(prompt);
  if (!changed) return;
  input.setAttribute("data-terax-block-prompt", String(prompt));
  surface?.setCursorEnabled(!prompt);
  if (session.visible && session.focused) focusSessionSurface(session, surface);
}

/**
 * Cell height only: a plain read of cached font metrics. The per-frame block
 * overlay needs nothing else, and unlike {@link ghosttyBlockGeometry} it forces
 * no layout.
 */
export function ghosttyBlockCellHeight(leafId: number): number {
  return sessions.get(leafId)?.surface?.cellSize().height ?? 0;
}

/**
 * Surface top edge plus cell height. Reads the bounding rect (forces layout),
 * so it is for one-off pointer hit-testing, never for per-frame work.
 */
export function ghosttyBlockGeometry(
  leafId: number,
): { top: number; height: number } | null {
  const surface = sessions.get(leafId)?.surface;
  return surface
    ? {
        top: surface.eventTarget().getBoundingClientRect().top,
        height: surface.cellSize().height,
      }
    : null;
}

function attachGhosttySurface(
  session: GhosttySession,
  surface: GhosttySurface,
): void {
  if (!session.container) return;
  surface.attach(session.container);
  surface.setVisible(true);
  surface.setFocused(session.focused);
  applyBlockInputMode(session, surface);
  if (session.focused) focusSessionSurface(session, surface);
}

function createWebGlFallbackSurface(
  session: GhosttySession,
  generation: number,
  options: GhosttySurfaceBaseOptions,
  Surface: typeof WebGlTerminalSurface,
): WebGlTerminalSurface {
  const surface = new Surface({
    ...options,
    onError: (error) => {
      queueMicrotask(() => {
        if (
          !session.disposed &&
          generation === session.generation &&
          session.surface === surface
        ) {
          reportRendererFailure(session, error);
        }
      });
    },
  });
  return surface;
}

async function recoverGhosttyRenderer(
  session: GhosttySession,
  generation: number,
  cause?: Error,
): Promise<void> {
  const failedSurface = session.surface;
  const options = session.surfaceOptions;
  if (
    session.disposed ||
    generation !== session.generation ||
    !options ||
    !session.model ||
    (cause && failedSurface?.backend !== "ghostty-webgpu")
  )
    return;
  try {
    if (!(await replaceGhosttySurface(session, generation, options))) return;
  } catch (error) {
    if (
      session.disposed ||
      generation !== session.generation ||
      session.surface !== failedSurface
    )
      return;
    const failure = toError(error);
    reportRendererFailure(
      session,
      cause
        ? new Error(
            `WebGPU failed (${cause.message}); WebGL fallback failed (${failure.message})`,
          )
        : failure,
    );
    return;
  }
  if (cause)
    console.warn(
      "[terax] WebGPU renderer failed; preserved the live Ghostty model, PTY, and scrollback with WebGL:",
      cause.message,
    );
}

async function replaceGhosttySurface(
  session: GhosttySession,
  generation: number,
  options: GhosttySurfaceBaseOptions,
): Promise<GhosttySurface | null> {
  session.cancelFocusRetry?.();
  return loadSessionRenderer(
    session,
    generation,
    () =>
      Promise.all([
        import("@/modules/terminal/ghostty/webgl/WebGlTerminalSurface"),
        import("./replaceSessionSurface"),
      ]),
    ([renderer, { replaceSessionSurface }]) => {
      const currentOptions = session.surfaceOptions ?? options;
      const replacement = replaceSessionSurface(
        session,
        () =>
          createWebGlFallbackSurface(
            session,
            generation,
            currentOptions,
            renderer.WebGlTerminalSurface,
          ),
        (surface) => {
          if (session.visible && session.container)
            attachGhosttySurface(session, surface);
        },
        (surface) => createGhosttyInput(session, currentOptions.model, surface),
      );
      session.rendererError = null;
      session.callbacks.onError?.(sessionFailure(session));
      session.callbacks.onSearchReady?.(replacement.searchController());
      return replacement;
    },
  );
}

function reportRendererFailure(session: GhosttySession, error: Error): void {
  if (session.disposed) return;
  session.cancelFocusRetry?.();
  logSurfaceError(session.surface?.backend ?? session.backend, error);
  session.rendererError = error.message;
  session.surface?.setVisible(false);
  session.surface?.detach();
  session.callbacks.onError?.(sessionFailure(session));
}

function sessionFailure(session: GhosttySession): GhosttySessionFailure | null {
  if (session.startupError)
    return { kind: "startup", message: session.startupError };
  if (session.rendererError)
    return { kind: "renderer", message: session.rendererError };
  return null;
}

function logSurfaceError(backend: GhosttyBackend, error: Error): void {
  console.error(
    `[terax] ${backend} surface failed:`,
    error.message,
    error.stack ?? error,
  );
}

function toError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function createStartupTimings(): GhosttyStartupTimings {
  return {
    startedAt: performance.now(),
    fontsReadyMs: null,
    coreReadyMs: null,
    gpuReadyMs: null,
    modelReadyMs: null,
    surfaceReadyMs: null,
    ptyReadyMs: null,
    firstOutputMs: null,
    firstFrameMs: null,
    firstPromptMs: null,
  };
}

async function updateSessionFont(
  session: GhosttySession,
  font: TerminalFontSpec,
): Promise<void> {
  if (fontSpecKey(session.font) === fontSpecKey(font)) return;
  session.font = font;
  if (session.surface && !session.disposed)
    await applySessionFont(session, font);
}

async function applySessionFont(
  session: GhosttySession,
  font: TerminalFontSpec,
): Promise<void> {
  const generation = session.generation;
  await ensureMonoFontsLoaded();
  await document.fonts.ready;
  const metrics = await measureTerminalFont(font);
  if (
    generation !== session.generation ||
    session.disposed ||
    !session.surface ||
    fontSpecKey(session.font) !== fontSpecKey(font)
  ) {
    return;
  }
  session.surface.setFontMetrics(metrics);
  ghosttyBlocks(session.leafId)?.changed();
  if (session.surfaceOptions)
    session.surfaceOptions = { ...session.surfaceOptions, metrics };
}

type PtyWrite =
  | Uint8Array
  | {
      run(id: number): Promise<unknown>;
      readonly byteLength: number;
      cancel?(): void;
    };

class BoundedPtyWriter {
  private readonly queue: PtyWrite[] = [];
  private pty: PtySession | null = null;
  private flushing = false;
  private disposed = false;
  pendingBytes = 0;

  constructor(private readonly onError: (error: unknown) => void) {}

  attach(pty: PtySession): void {
    if (this.disposed) return;
    this.pty = pty;
    void this.flush();
  }

  detach(): void {
    this.pty = null;
  }

  clear(): void {
    for (const entry of this.queue) {
      if (!(entry instanceof Uint8Array)) entry.cancel?.();
    }
    this.queue.length = 0;
    this.pendingBytes = 0;
  }

  enqueue(write: PtyWrite): boolean {
    if (
      this.disposed ||
      this.pendingBytes + write.byteLength > MAX_PENDING_INPUT_BYTES ||
      (write.byteLength === 0 && write instanceof Uint8Array)
    )
      return false;
    this.queue.push(write);
    this.pendingBytes += write.byteLength;
    void this.flush();
    return true;
  }

  dispose(): void {
    this.disposed = true;
    this.pty = null;
    this.clear();
  }

  private async flush(): Promise<void> {
    if (this.flushing || this.disposed || !this.pty) return;
    this.flushing = true;
    try {
      while (!this.disposed && this.pty && this.queue.length > 0) {
        const pty = this.pty;
        const first = this.queue[0];
        try {
          if (first instanceof Uint8Array) {
            await pty.write(this.takeBatch(first));
          } else {
            this.queue.shift();
            this.pendingBytes -= first.byteLength;
            await first.run(pty.id);
          }
        } catch (error) {
          this.onError(error);
          return;
        }
      }
    } finally {
      this.flushing = false;
      if (!this.disposed && this.pty && this.queue.length > 0) {
        queueMicrotask(() => void this.flush());
      }
    }
  }

  private takeBatch(first: Uint8Array): Uint8Array {
    let length = first.byteLength;
    let count = 1;
    while (length < MAX_WRITE_BATCH_BYTES && count < this.queue.length) {
      const next = this.queue[count];
      if (!(next instanceof Uint8Array)) break;
      const nextLength = next.byteLength;
      if (length + nextLength > MAX_WRITE_BATCH_BYTES) break;
      length += nextLength;
      count += 1;
    }

    if (count === 1) {
      this.queue.shift();
      this.pendingBytes -= length;
      return first;
    }
    const batch = new Uint8Array(length);
    let offset = 0;
    // Only the contiguous byte entries counted above belong to this batch.
    for (let index = 0; index < count; index += 1) {
      const chunk = this.queue[index] as Uint8Array;
      batch.set(chunk, offset);
      offset += chunk.byteLength;
    }
    this.queue.splice(0, count);
    this.pendingBytes -= length;
    return batch;
  }
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    for (const leafId of [...sessions.keys()]) disposeGhosttySession(leafId);
  });
}
