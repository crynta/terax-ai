import { BoundedPtyWriter } from "@/features/terminal/lib/BoundedPtyWriter";
import { describe, expect, it, vi } from "vitest";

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
      writer.attach({ id: 1, write });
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
      writer.attach({ id: 1, write });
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

  it("keeps an encoded native input between its surrounding byte writes", async () => {
    const calls: (number | string)[] = [];
    const paste = new Uint8Array(64 * 1024 + 1);
    const write = async (bytes: Uint8Array) => {
      calls.push(bytes.byteLength);
    };
    const run = vi.fn(async (id: number) => {
      calls.push(`native:${id}`);
    });
    const writer = new BoundedPtyWriter(vi.fn());
    try {
      expect(writer.enqueue(paste)).toBe(true);
      expect(writer.enqueue({ byteLength: 100, run })).toBe(true);
      expect(writer.enqueue(Uint8Array.of(13, 10))).toBe(true);
      writer.attach({ id: 1, write });
      await vi.waitFor(() => expect(writer.pendingBytes).toBe(0));
      expect(calls).toEqual([64 * 1024, 1, "native:1", 2]);
    } finally {
      writer.dispose();
    }
  });
});
