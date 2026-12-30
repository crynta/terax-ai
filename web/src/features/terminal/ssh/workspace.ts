import { wireColors } from "@/features/terminal/lib/ptyColors";
import { commands, type SshTerminal } from "@/core/commands";
import {
  outputHub,
  type PtyColors,
  type PtySession,
} from "@/features/terminal/lib/ptyBridge";
import {
  PtyOutputReceiver,
  type PtyOutputStatus,
} from "@/features/terminal/lib/PtyOutputReceiver";
import type { GhosttyTerminalEvent } from "@terax/ghostty-core/protocol";
import { invoke } from "@tauri-apps/api/core";

type Destination = Readonly<{ host: string; root: string }>;
type Terminal = {
  cols: number;
  rows: number;
  colors?: PtyColors;
  onData(
    bytes: Uint8Array,
    report: (event: GhosttyTerminalEvent) => void,
  ): void | Promise<void>;
  onDirectory?(hint: string): void;
  onExit(code: number): void;
  onStatus(status: PtyOutputStatus, retry: () => void): void;
};

function streamHex(bytes: Uint8Array | undefined) {
  if (bytes?.byteLength !== 8) throw new Error("Terminal stream unavailable");
  return new DataView(bytes.buffer, bytes.byteOffset, 8)
    .getBigUint64(0, true)
    .toString(16)
    .padStart(16, "0");
}

// A shell can describe a folder. That never selects a root for file or Git commands.
function directoryReporter(root: string, report: (path: string) => void) {
  let inCommand = false;
  return (event: GhosttyTerminalEvent) => {
    if (event.type === "prompt-end" || event.type === "end-of-input")
      inCommand = true;
    if (event.type === "prompt-start" || event.type === "end-of-command")
      inCommand = false;
    if (event.type !== "pwd" || inCommand || event.uri.length > 12_288) return;
    const match = /^file:\/\/[^/]*\/([^?#]*)$/u.exec(event.uri);
    if (!match) return;
    let path: string;
    try {
      path = decodeURIComponent(`/${match[1]}`);
    } catch {
      return;
    }
    if (path !== root && !path.startsWith(`${root}/`)) return;
    if (
      /[\\:\p{Cc}\p{Cf}]/u.test(path) ||
      path
        .slice(1)
        .split("/")
        .some((part) => !part || part === "." || part === "..")
    )
      return;
    report(path);
  };
}

export class SshWorkspace {
  readonly destination: Destination;
  private generation = 0;
  private opening = false;
  private active?: SshTerminal;
  private terminal?: PtySession;

  constructor(destination: Destination) {
    this.destination = Object.freeze({ ...destination });
  }

  get clientRunning() {
    return this.active !== undefined;
  }

  async connect(
    confirm: (target: Destination) => Promise<boolean>,
    pane: Terminal,
  ): Promise<PtySession | undefined> {
    if (this.opening || this.active)
      throw new Error("SSH terminal already open");
    this.opening = true;
    const generation = ++this.generation;
    const current = () => this.generation === generation;
    try {
      if (!(await confirm(this.destination)) || !current()) return;
      const hub = outputHub(commands.ptyStreamOpen);
      await hub.ensureStream();
      if (!current()) return;
      const stream = streamHex(hub.streamToken);
      const { host, root } = this.destination;
      const id = await commands.sshTerminalOpen(
        stream,
        host,
        root,
        pane.cols,
        pane.rows,
        pane.colors ? wireColors(pane.colors) : null,
      );
      const key = { id, stream };
      const close = async () => {
        await commands.sshTerminalUpdate(key, { kind: "close" });
      };
      if (!current()) {
        await close();
        return;
      }

      const report = directoryReporter(root, (path) => {
        if (current()) pane.onDirectory?.(path);
      });
      let handle: ReturnType<typeof hub.register>;
      const receiver = new PtyOutputReceiver(
        (bytes) => pane.onData(bytes, report),
        (bytes) => handle.progress(bytes),
        (status) =>
          pane.onStatus(status, () => {
            if (current()) hub.retry();
          }),
      );
      const detach = () => {
        if (!current()) return false;
        this.generation++;
        this.opening = false;
        this.active = undefined;
        this.terminal = undefined;
        receiver.dispose();
        hub.unregister(id);
        return true;
      };
      try {
        handle = hub.register(id, receiver, (code) => {
          if (detach()) pane.onExit(code);
        });
        const headers = { "x-pty-id": String(id), "x-pty-stream": stream };
        const terminal: PtySession = {
          id,
          write: async (data) => {
            if (!current()) throw new Error("SSH session ended");
            await invoke(
              "ssh_terminal_write",
              typeof data === "string" ? new TextEncoder().encode(data) : data,
              { headers },
            );
          },
          resize: async (cols, rows) => {
            if (current())
              await commands.sshTerminalUpdate(key, {
                kind: "resize",
                cols,
                rows,
              });
          },
          setColors: async (colors) => {
            if (current())
              await commands.sshTerminalUpdate(key, {
                kind: "colors",
                colors: wireColors(colors),
              });
          },
          close: async () => {
            if (detach()) await close();
          },
        };
        this.active = key;
        this.terminal = terminal;
        receiver.start();
        return terminal;
      } catch (error) {
        if (detach()) await close();
        throw error;
      }
    } finally {
      if (current()) this.opening = false;
    }
  }

  async disconnect(): Promise<void> {
    if (this.terminal) await this.terminal.close();
    else {
      this.generation++;
      this.opening = false;
    }
  }
}
