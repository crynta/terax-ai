import { Channel } from "@tauri-apps/api/core";
import type {
  LspExitInfo,
  LspSpawnConfig,
  LspTransport,
} from "./sessionController";

type LspIpc = {
  spawn(
    config: LspSpawnConfig,
    onMessage: Channel<ArrayBuffer>,
    onExit: Channel<LspExitInfo>,
  ): Promise<number>;
  send(id: number, message: string): Promise<unknown>;
  kill(id: number): Promise<unknown>;
};

type ServerRequest = {
  jsonrpc: "2.0";
  id: number | string;
  method: string;
  params?: unknown;
};

function isServerRequest(msg: unknown): msg is ServerRequest {
  return (
    typeof msg === "object" &&
    msg !== null &&
    "jsonrpc" in msg &&
    msg.jsonrpc === "2.0" &&
    "id" in msg &&
    (typeof msg.id === "number" || typeof msg.id === "string") &&
    "method" in msg &&
    typeof msg.method === "string"
  );
}

export class ChannelLspTransport implements LspTransport {
  constructor(private native: LspIpc) {}
  private spawning: Promise<number> | null = null;
  private sessionId: number | null = null;
  private closed = false;
  private closing: Promise<void> | null = null;
  private onMsg: ((message: string) => void) | null = null;
  private onCloseCb: (() => void) | null = null;
  private onErrorCb: ((error: Error) => void) | null = null;
  private backlog: string[] = [];
  exitInfo: LspExitInfo | null = null;

  async start(config: LspSpawnConfig): Promise<void> {
    if (this.closed || this.spawning || this.sessionId !== null) {
      throw new Error("Language server transport already started or closed");
    }
    const decoder = new TextDecoder();
    const onMessage = new Channel<ArrayBuffer>();
    onMessage.onmessage = (buf) => {
      if (this.closed) return;
      const text = decoder.decode(buf);
      if (this.sessionId === null) this.backlog.push(text);
      else this.deliver(text);
    };
    const onExit = new Channel<LspExitInfo>();
    onExit.onmessage = (info) => {
      this.exitInfo = info;
      this.closed = true;
      this.backlog = [];
      this.onCloseCb?.();
      this.onCloseCb = null;
    };
    this.spawning = this.native.spawn(config, onMessage, onExit);
    try {
      this.sessionId = await this.spawning;
    } finally {
      this.spawning = null;
    }
    if (this.closed) return;
    const queued = this.backlog;
    this.backlog = [];
    for (const message of queued) this.deliver(message);
  }

  private deliver(text: string) {
    if (this.answerServerRequest(text)) return;
    if (this.onMsg) this.onMsg(text);
    else this.backlog.push(text);
  }

  // Consume requests before CodeMirror's generic handler can send a second reply.
  private answerServerRequest(text: string): boolean {
    // Cheap pre-check: requests carry both markers; skips a redundant
    // JSON.parse of large notification payloads like publishDiagnostics.
    if (!text.includes('"id"') || !text.includes('"method"')) return false;
    let msg: unknown;
    try {
      msg = JSON.parse(text);
    } catch {
      return false;
    }
    if (!isServerRequest(msg)) return false;
    const reply = (body: Record<string, unknown>) =>
      this.send(JSON.stringify({ jsonrpc: "2.0", id: msg.id, ...body }));
    switch (msg.method) {
      case "workspace/configuration": {
        const items = (msg.params as { items?: unknown } | undefined)?.items;
        reply({ result: Array.isArray(items) ? items.map(() => null) : [] });
        return true;
      }
      case "window/workDoneProgress/create":
      case "client/registerCapability":
      case "client/unregisterCapability":
      case "window/showMessageRequest":
      case "workspace/workspaceFolders":
        reply({ result: null });
        return true;
      default:
        reply({
          error: { code: -32601, message: `unhandled method ${msg.method}` },
        });
        return true;
    }
  }

  send(message: string): void {
    if (this.sessionId == null || this.closed) return;
    void this.native.send(this.sessionId, message).catch((e) => {
      this.onErrorCb?.(new Error(String(e)));
    });
  }

  onMessage(callback: (message: string) => void): void {
    this.onMsg = callback;
    if (this.backlog.length > 0) {
      const queued = this.backlog;
      this.backlog = [];
      for (const m of queued) callback(m);
    }
  }

  onClose(callback: () => void): void {
    if (this.closed) callback();
    else this.onCloseCb = callback;
  }

  onError(callback: (error: Error) => void): void {
    this.onErrorCb = callback;
  }

  close(): void {
    void this.stop().catch((error) =>
      console.error("[lsp] shutdown failed", error),
    );
  }

  stop(): Promise<void> {
    if (this.closing) return this.closing;
    this.closed = true;
    this.backlog = [];
    this.closing = this.shutdown().catch((error) => {
      this.closing = null;
      throw error;
    });
    return this.closing;
  }

  private async shutdown(): Promise<void> {
    // start() reports spawn failures. Only a successful spawn needs reaping.
    if (this.spawning) await this.spawning.catch(() => {});
    if (this.sessionId !== null && !this.exitInfo) {
      await this.native.kill(this.sessionId);
    }
    this.sessionId = null;
  }
}
