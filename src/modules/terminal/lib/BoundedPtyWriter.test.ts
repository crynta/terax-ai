import { describe, expect, it, vi } from "vitest";
import { BoundedPtyWriter } from "./BoundedPtyWriter";

describe("BoundedPtyWriter", () => {
  it("counts an in-flight write toward the pending input limit", async () => {
    let finish = () => {};
    const write = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    const writer = new BoundedPtyWriter(vi.fn());
    try {
      writer.attach({ write });
      expect(writer.enqueue(new Uint8Array(256 * 1024))).toBe(true);
      expect(write).toHaveBeenCalledOnce();
      expect(writer.pendingBytes).toBe(256 * 1024);
      expect(writer.enqueue(Uint8Array.of(1))).toBe(false);
      finish();
      await vi.waitFor(() => expect(write).toHaveBeenCalledTimes(2));
      expect(writer.pendingBytes).toBe(192 * 1024);
      expect(writer.enqueue(Uint8Array.of(1))).toBe(true);
    } finally {
      writer.dispose();
      finish();
    }
  });

  it("splits a large paste into bounded writes without reordering bytes", async () => {
    const maxBatch = 64 * 1024;
    const paste = Uint8Array.from(
      { length: maxBatch * 2 + 13 },
      (_, i) => i % 251,
    );
    const tail = Uint8Array.of(13, 10);
    const write = vi.fn(async (_bytes: Uint8Array) => {});
    const onError = vi.fn();
    const writer = new BoundedPtyWriter(onError);
    try {
      expect(writer.enqueue(paste)).toBe(true);
      expect(writer.enqueue(tail)).toBe(true);
      writer.attach({ write });
      await vi.waitFor(() => expect(write).toHaveBeenCalledTimes(3));
      const chunks = write.mock.calls.map(([bytes]) => bytes);
      expect(chunks.map((bytes) => bytes.length)).toEqual([
        maxBatch,
        maxBatch,
        15,
      ]);
      expect(Buffer.concat(chunks).equals(Buffer.concat([paste, tail]))).toBe(
        true,
      );
      expect(writer.pendingBytes).toBe(0);
      expect(onError).not.toHaveBeenCalled();
    } finally {
      writer.dispose();
    }
  });
  it("keeps a native command between the byte writes that surround it", async () => {
    const calls: Array<Uint8Array | number> = [];
    const pty = {
      id: 7,
      async write(bytes: Uint8Array) {
        calls.push(bytes);
      },
    };
    const writer = new BoundedPtyWriter<typeof pty>(vi.fn());
    const before = Uint8Array.of(1);
    const after = Uint8Array.of(2);
    try {
      writer.enqueue(before);
      writer.enqueue({
        byteLength: 0,
        async run({ id }) {
          calls.push(id);
        },
      });
      writer.enqueue(after);
      writer.attach(pty);
      await vi.waitFor(() => expect(calls).toEqual([before, pty.id, after]));
    } finally {
      writer.dispose();
    }
  });
});
