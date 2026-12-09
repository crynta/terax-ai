const MAX_PENDING_INPUT_BYTES = 256 * 1024;
const MAX_WRITE_BATCH_BYTES = 64 * 1024;

type PtyWriter = { write(bytes: Uint8Array): Promise<void> };

type PtyWrite<T> =
  | Uint8Array
  | {
      readonly byteLength: number;
      run(pty: T): Promise<unknown>;
      cancel?(): void;
    };

export class BoundedPtyWriter<T extends PtyWriter = PtyWriter> {
  private readonly queue: PtyWrite<T>[] = [];
  private pty: T | null = null;
  private flushing = false;
  private disposed = false;
  private queuedBytes = 0;
  private inFlightBytes = 0;

  constructor(private readonly onError: (error: unknown) => void) {}

  get pendingBytes(): number {
    return this.queuedBytes + this.inFlightBytes;
  }

  attach(pty: T): void {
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

  enqueue(write: PtyWrite<T>): boolean {
    if (
      this.disposed ||
      (write instanceof Uint8Array && write.byteLength === 0) ||
      this.pendingBytes + write.byteLength > MAX_PENDING_INPUT_BYTES
    ) {
      return false;
    }
    if (
      !(write instanceof Uint8Array) ||
      write.byteLength <= MAX_WRITE_BATCH_BYTES
    ) {
      this.queue.push(write);
    } else {
      for (
        let offset = 0;
        offset < write.byteLength;
        offset += MAX_WRITE_BATCH_BYTES
      )
        this.queue.push(write.subarray(offset, offset + MAX_WRITE_BATCH_BYTES));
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
            await first.run(pty);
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
    while (count < this.queue.length) {
      const next = this.queue[count];
      if (!(next instanceof Uint8Array)) break;
      const nextLength = next.byteLength;
      if (length + nextLength > MAX_WRITE_BATCH_BYTES) break;
      length += nextLength;
      count += 1;
      if (length >= MAX_WRITE_BATCH_BYTES) break;
    }

    if (count === 1) {
      this.queue.shift();
      this.queuedBytes -= length;
      return first;
    }
    const batch = new Uint8Array(length);
    let offset = 0;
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
