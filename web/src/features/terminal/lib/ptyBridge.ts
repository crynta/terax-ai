import type { WorkspaceEnv } from "@/core/commands";
import type { TerminalGpuTheme } from "@/features/terminal/ghostty/gpu/terminalVisuals";
import { NativeTerminalInitializationError } from "@/features/terminal/ghostty/initializeTerminalCore";
import {
  type PtyNativeOutput,
  PtyOutputHub,
  type PtyStreamTransport,
} from "@/features/terminal/lib/PtyOutputHub";
import {
  PtyOutputReceiver,
  type PtyOutputStatus,
} from "@/features/terminal/lib/PtyOutputReceiver";
import {
  bindLeafPty,
  leafPresentationClass,
  type PtyPresentationClass,
  ptyPresentationDiagnostics,
  unbindLeafPty,
} from "@/features/terminal/lib/ptyPresentation";
import { tokenBytes } from "@/features/terminal/lib/ptyWire";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { terminalPage } from "./ptyPage";

const textEncoder = new TextEncoder();
const receivers = new Map<number, PtyOutputReceiver>();

/**
 * The webview side of the `terax-pty` scheme. Requests are plain `fetch`es to
 * a custom protocol (the same mechanism Tauri's own IPC uses), so no per-chunk
 * channel eval or per-acknowledgement invoke is needed.
 */
function tauriTransport(streamOpen: PtyIpc["streamOpen"]): PtyStreamTransport {
  const request = (
    path: string,
    body: Uint8Array<ArrayBuffer>,
    signal?: AbortSignal,
  ) =>
    fetch(convertFileSrc(path, "terax-pty"), {
      method: "POST",
      body,
      signal,
      cache: "no-store",
      credentials: "omit",
      referrerPolicy: "no-referrer",
    });
  return {
    open: async () => tokenBytes(await streamOpen()),
    poll: async (body, signal) => {
      const response = await request("poll", body, signal);
      return {
        status: response.status,
        body: new Uint8Array(await response.arrayBuffer()),
      };
    },
    ack: async (body) => {
      const response = await request("ack", body);
      await response.arrayBuffer();
      return { status: response.status, body: new Uint8Array(0) };
    },
  };
}

let hub: PtyOutputHub | null = null;

function outputHub(streamOpen: PtyIpc["streamOpen"]): PtyOutputHub {
  hub ??= new PtyOutputHub(tauriTransport(streamOpen));
  return hub;
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    hub?.dispose();
    hub = null;
  });
}

export function ptyTransportDiagnostics() {
  return {
    hub: hub?.diagnostics() ?? null,
    presentation: ptyPresentationDiagnostics(),
    receivers: [...receivers].map(([id, receiver]) => ({
      id,
      ...receiver.diagnostics(),
    })),
  };
}

export type PtyHandlers = {
  native?: (
    id: number,
    fail: (error: unknown) => void,
  ) => PtyNativeOutput & { refresh(): void; dispose(): void };
  onData: (bytes: Uint8Array) => void | Promise<void>;
  onExit?: (code: number) => void;
  onOutputStatus?: (status: PtyOutputStatus) => void;
};

/** What native answers `OSC 4/10/11/12` and `CSI ? 996 n` queries from. */
export type PtyColors = Pick<
  TerminalGpuTheme,
  "foreground" | "background" | "cursor" | "palette"
>;

export type PtySession = {
  id: number;
  write: (data: string | Uint8Array) => Promise<void>;
  resize: (cols: number, rows: number) => Promise<void>;
  setColors: (colors: PtyColors) => Promise<void>;
  close: () => Promise<void>;
  requestNativeRefresh?: () => void;
};

type PtyPane = number | { leafId: number; tabId: number; page?: number | null };

type PtyOpenArgs = {
  cols: number;
  rows: number;
  cwd: string | null;
  workspace: WorkspaceEnv;
  blocks: boolean;
  shell: string | null;
  paneId: PtyPane | null;
  presentation:
    | PtyPresentationClass
    | { class: PtyPresentationClass; nativeVt: true }
    | null;
  colors: PtyColors | null;
};

type PtyIpc = {
  open(args: PtyOpenArgs): Promise<number>;
  streamOpen(): Promise<string>;
  resize(id: number, cols: number, rows: number): Promise<unknown>;
  setColors(id: number, colors: PtyColors): Promise<unknown>;
  close(id: number): Promise<unknown>;
};

const legacyIpc: PtyIpc = {
  open: (args) => invoke("pty_open", args),
  streamOpen: () => invoke("pty_stream_open", { page: terminalPage }),
  resize: (id, cols, rows) => invoke("pty_resize", { id, cols, rows }),
  setColors: (id, colors) => invoke("pty_set_colors", { id, colors }),
  close: (id) => invoke("pty_close", { id, page: terminalPage }),
};

type PtyBridgeServices = {
  ipc?: PtyIpc;
  getWorkspace(pane?: PtyPane): WorkspaceEnv;
  ensureAgentActivity(): Promise<void>;
  clearAgentActivity(id: number): void;
  showOutputPaused(
    status: "stalled" | "failed",
    retry: () => void,
    dismissPrevious: (() => void) | undefined,
  ): () => void;
};

export function createPtyBridge(deps: PtyBridgeServices) {
  const ipc = deps.ipc ?? legacyIpc;
  return async function openPty(
    cols: number,
    rows: number,
    handlers: PtyHandlers,
    cwd?: string,
    blocks?: boolean,
    shell?: string,
    paneId?: PtyPane,
    colors?: PtyColors,
  ): Promise<PtySession> {
    const stream = outputHub(ipc.streamOpen);
    const leafId = typeof paneId === "number" ? paneId : paneId?.leafId;
    let id: number | null = null;
    let released = false;
    let nativeOutput:
      | ReturnType<NonNullable<PtyHandlers["native"]>>
      | undefined;
    let dismissNotice: (() => void) | undefined;
    let progress: ((processedBytes: number) => void) | null = null;
    const receiver = new PtyOutputReceiver(
      handlers.onData,
      (processedBytes) => progress?.(processedBytes),
      (status) => {
        handlers.onOutputStatus?.(status);
        if (status === "running") {
          dismissNotice?.();
          dismissNotice = undefined;
        } else if (status === "stalled" || status === "failed") {
          dismissNotice = deps.showOutputPaused(
            status,
            () => stream.retry(),
            dismissNotice,
          );
        }
      },
    );
    const releaseHandlers = () => {
      if (released) return;
      released = true;
      receiver.dispose();
      if (id !== null) {
        nativeOutput?.dispose();
        stream.unregister(id);
        receivers.delete(id);
        deps.clearAgentActivity(id);
        if (leafId !== undefined) unbindLeafPty(leafId, id);
      }
      dismissNotice?.();
    };

    const presentation =
      leafId === undefined ? undefined : leafPresentationClass(leafId);
    try {
      await deps.ensureAgentActivity();
      await stream.ensureStream();
    } catch (error) {
      releaseHandlers();
      throw error;
    }
    try {
      id = await ipc.open({
        cols,
        rows,
        cwd: cwd ?? null,
        workspace: deps.getWorkspace(paneId),
        blocks: blocks ?? false,
        shell: shell ?? null,
        paneId:
          typeof paneId === "object" && terminalPage !== null
            ? { ...paneId, page: terminalPage }
            : (paneId ?? null),
        presentation: handlers.native
          ? { class: presentation ?? "focused", nativeVt: true }
          : (presentation ?? null),
        colors: colors ?? null,
      });
    } catch (error) {
      releaseHandlers();
      if (handlers.native) {
        const nativeError =
          NativeTerminalInitializationError.fromPtyOpen(error);
        if (nativeError) throw nativeError;
      }
      throw error;
    }
    const sessionId = id;
    if (released) {
      deps.clearAgentActivity(sessionId);
    } else {
      receivers.set(sessionId, receiver);
      nativeOutput = handlers.native?.(sessionId, (error) =>
        receiver.fail(error),
      );
      // Native holds this terminal's output until it is registered here, so no
      // frame can precede this call.
      progress = stream.register(
        sessionId,
        receiver,
        (code) => {
          try {
            handlers.onExit?.(code);
          } finally {
            releaseHandlers();
          }
        },
        nativeOutput,
      ).progress;
      if (leafId !== undefined && presentation !== undefined)
        bindLeafPty(leafId, sessionId, presentation);
    }
    receiver.start();

    let closed = false;
    const headers = { "x-pty-id": String(sessionId) };

    return {
      id: sessionId,
      ...(nativeOutput && {
        requestNativeRefresh: nativeOutput.refresh,
      }),
      // Raw bytes + id header: no JSON round-trip on the per-keystroke path.
      write: (data) =>
        invoke(
          "pty_write",
          typeof data === "string" ? textEncoder.encode(data) : data,
          { headers },
        ),
      resize: async (c, r) => {
        await ipc.resize(sessionId, c, r);
      },
      setColors: async (next) => {
        if (!closed) await ipc.setColors(sessionId, next);
      },
      close: async () => {
        if (closed) return;
        closed = true;
        releaseHandlers();
        await ipc.close(sessionId);
      },
    };
  };
}
