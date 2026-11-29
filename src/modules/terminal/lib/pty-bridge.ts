import {
  clearAgentActivity,
  ensureAgentActivityListener,
} from "@/modules/terminal/lib/agentActivity";
import {
  type PtyStreamTransport,
  type PtyNativeReceiver,
  PtyOutputHub,
} from "@/modules/terminal/lib/PtyOutputHub";
import {
  PtyOutputReceiver,
  type PtyOutputStatus,
} from "@/modules/terminal/lib/PtyOutputReceiver";
import {
  bindLeafPty,
  leafPresentationClass,
  ptyPresentationDiagnostics,
  unbindLeafPty,
} from "@/modules/terminal/lib/ptyPresentation";
import { tokenBytes } from "@/modules/terminal/lib/ptyWire";
import type { TerminalGpuTheme } from "@/modules/terminal/ghostty/gpu/terminalVisuals";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";

const textEncoder = new TextEncoder();
const receivers = new Map<number, PtyOutputReceiver>();

/**
 * The webview side of the `terax-pty` scheme. Requests are plain `fetch`es to
 * a custom protocol (the same mechanism Tauri's own IPC uses), so no per-chunk
 * channel eval or per-acknowledgement invoke is needed.
 */
function tauriTransport(): PtyStreamTransport {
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
    open: async () => tokenBytes(await invoke<string>("pty_stream_open")),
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

function outputHub(): PtyOutputHub {
  hub ??= new PtyOutputHub(tauriTransport());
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
  native?: Pick<PtyNativeReceiver, "receive" | "reset">;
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

export async function openPty(
  cols: number,
  rows: number,
  handlers: PtyHandlers,
  cwd?: string,
  blocks?: boolean,
  shell?: string,
  paneId?: number,
  colors?: PtyColors,
): Promise<PtySession> {
  const stream = outputHub();
  let id: number | null = null;
  let released = false;
  let nativeTick: ReturnType<
    typeof import("@/modules/terminal/ghostty/core/nativeTick")["registerNativeTick"]
  > | null = null;
  let nativeTicks:
    | typeof import("@/modules/terminal/ghostty/core/nativeTick")
    | null = null;
  let notice: string | number | undefined;
  let progress: ((processedBytes: number) => void) | null = null;
  const receiver = new PtyOutputReceiver(
    handlers.onData,
    (processedBytes) => progress?.(processedBytes),
    (status) => {
      handlers.onOutputStatus?.(status);
      if (status === "running") {
        if (notice !== undefined) toast.dismiss(notice);
        notice = undefined;
      } else if (status === "stalled" || status === "failed") {
        notice = toast.error("Terminal output paused", {
          id: notice,
          duration: Number.POSITIVE_INFINITY,
          description:
            status === "failed"
              ? "The terminal could not process output. Reopen this terminal to recover."
              : "Waiting for the terminal connection. Delivery will resume automatically.",
          action:
            status === "failed"
              ? undefined
              : { label: "Retry", onClick: () => stream.retry() },
        });
      }
    },
  );
  const releaseHandlers = () => {
    if (released) return;
    released = true;
    receiver.dispose();
    if (id !== null) {
      nativeTick?.dispose();
      stream.unregister(id);
      receivers.delete(id);
      clearAgentActivity(id);
      if (paneId !== undefined) unbindLeafPty(paneId, id);
    }
    if (notice !== undefined) toast.dismiss(notice);
  };

  const presentation =
    paneId === undefined ? undefined : leafPresentationClass(paneId);
  try {
    if (handlers.native)
      nativeTicks = await import("@/modules/terminal/ghostty/core/nativeTick");
    await ensureAgentActivityListener();
    await stream.ensureStream();
    id = await invoke<number>("pty_open", {
      cols,
      rows,
      cwd: cwd ?? null,
      workspace: currentWorkspaceEnv(),
      blocks: blocks ?? false,
      shell: shell ?? null,
      paneId: paneId ?? null,
      presentation: handlers.native
        ? { class: presentation ?? "focused", nativeVt: true }
        : (presentation ?? null),
      colors: colors ?? null,
    });
  } catch (error) {
    releaseHandlers();
    throw error;
  }
  const sessionId = id;
  if (released) {
    clearAgentActivity(sessionId);
  } else {
    receivers.set(sessionId, receiver);
    nativeTick =
      nativeTicks?.registerNativeTick(sessionId, (error) => {
        nativeTick?.dispose();
        receiver.fail(error);
      }) ?? null;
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
      handlers.native && {
        ...handlers.native,
        requestTick: (refresh) => nativeTick?.request(refresh),
      },
    ).progress;
    if (paneId !== undefined && presentation !== undefined)
      bindLeafPty(paneId, sessionId, presentation);
  }
  receiver.start();

  let closed = false;
  const headers = { "x-pty-id": String(sessionId) };

  return {
    id: sessionId,
    ...(nativeTick && {
      requestNativeRefresh: () => nativeTick?.request(true),
    }),
    // Raw bytes + id header: no JSON round-trip on the per-keystroke path.
    write: (data) =>
      invoke(
        "pty_write",
        typeof data === "string" ? textEncoder.encode(data) : data,
        { headers },
      ),
    resize: (c, r) => invoke("pty_resize", { id: sessionId, cols: c, rows: r }),
    setColors: (next) =>
      closed
        ? Promise.resolve()
        : invoke("pty_set_colors", { id: sessionId, colors: next }),
    close: async () => {
      if (closed) return;
      closed = true;
      releaseHandlers();
      await invoke("pty_close", { id: sessionId });
    },
  };
}
