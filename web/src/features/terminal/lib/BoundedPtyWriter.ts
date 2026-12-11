const MAX_PENDING_INPUT_BYTES = 256 * 1024;
const INTERACTIVE_HEADROOM_BYTES = 8 * 1024;
const MAX_WRITE_BATCH_BYTES = 64 * 1024;

type PtyWriter = {
  readonly id: number;
  write(bytes: Uint8Array): Promise<void>;
};

type PtyWrite =
  | Uint8Array
  | {
      run(id: number): Promise<unknown>;
      readonly byteLength: number;
      cancel?(): void;
    };

export class BoundedPtyWriter {
  private readonly queue: PtyWrite[] = [];
  private pty: PtyWriter | null = null;
  private flushing = false;
  private disposed = false;
  private queuedBytes = 0;
  private inFlightBytes = 0;

  constructor(private readonly onError: (error: unknown) => void) {}

  get pendingBytes(): number {
    return this.queuedBytes + this.inFlightBytes;
  }

  attach(pty: PtyWriter): void {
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
    this.queuedBytes = 0;
  }

  enqueue(write: PtyWrite, interactive = false): boolean {
    if (
      this.disposed ||
      (write.byteLength === 0 && write instanceof Uint8Array)
    )
      return false;
    const limit =
      MAX_PENDING_INPUT_BYTES + (interactive ? INTERACTIVE_HEADROOM_BYTES : 0);
    if (write.byteLength > 0 && this.pendingBytes + write.byteLength > limit) {
      this.onError(new Error("Terminal input queue is full"));
      return false;
    }
    if (
      write instanceof Uint8Array &&
      write.byteLength > MAX_WRITE_BATCH_BYTES
    ) {
      for (
        let offset = 0;
        offset < write.byteLength;
        offset += MAX_WRITE_BATCH_BYTES
      )
        this.queue.push(write.subarray(offset, offset + MAX_WRITE_BATCH_BYTES));
    } else {
      this.queue.push(write);
    }
    this.queuedBytes += write.byteLength;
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
            const batch = this.takeBatch(first);
            this.inFlightBytes = batch.byteLength;
            await pty.write(batch);
          } else {
            this.queue.shift();
            this.queuedBytes -= first.byteLength;
            this.inFlightBytes = first.byteLength;
            await first.run(pty.id);
          }
        } catch (error) {
          this.onError(error);
          return;
        } finally {
          this.inFlightBytes = 0;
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
      this.queuedBytes -= length;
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
    this.queuedBytes -= length;
    return batch;
  }
}
