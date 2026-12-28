import { pendingNativeWrite } from "@/core/textClipboard";

export class LatestClipboardWrite {
  #pending: string | null = null;
  #queuedAfter: Promise<string> | null = null;
  #running = false;

  constructor(private readonly write: (text: string) => Promise<void>) {}

  enqueue(text: string): void {
    this.#pending = text;
    this.#queuedAfter = pendingNativeWrite;
    if (this.#running) return;
    this.#running = true;
    queueMicrotask(() => void this.#drain());
  }

  async #drain(): Promise<void> {
    try {
      while (this.#pending !== null) {
        const text = this.#pending;
        const queuedAfter = this.#queuedAfter;
        this.#pending = null;
        this.#queuedAfter = null;
        // A manual copy made after this parser event must stay newer.
        if (pendingNativeWrite && pendingNativeWrite !== queuedAfter) continue;
        try {
          await this.write(text);
        } catch {
          /* Later writes can still succeed. */
        }
      }
    } finally {
      this.#running = false;
    }
  }
}
