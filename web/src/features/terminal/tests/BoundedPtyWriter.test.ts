import { BoundedPtyWriter } from "@/features/terminal/lib/BoundedPtyWriter";
import { describe, expect, it, vi } from "vitest";

function deferredWrite() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("BoundedPtyWriter", () => {
  it("starts a replacement PTY without waiting for the old paste", async () => {
    const old = deferredWrite();
    const current = deferredWrite();
    const onError = vi.fn();
    const writer = new BoundedPtyWriter(onError);
    const cancel = vi.fn();
    const run = vi.fn(() => current.promise);
    const write = vi.fn(async (_bytes: Uint8Array) => {});
    try {
      writer.attach({ id: 1, write: () => old.promise });
      writer.enqueue(new Uint8Array(256 * 1024));
      writer.enqueue({ byteLength: 0, run: vi.fn(), cancel });
      writer.detach();
      writer.clear();
      expect(cancel).toHaveBeenCalledOnce();
      expect(writer.pendingBytes).toBe(0);

      writer.enqueue({ byteLength: 128, run });
      writer.attach({ id: 2, write });
      expect(run).toHaveBeenCalledExactlyOnceWith(2);
      writer.enqueue(Uint8Array.of(13));
      old.reject(new Error("old shell closed"));
      await Promise.resolve();
      expect(onError).not.toHaveBeenCalled();
      expect(writer.pendingBytes).toBe(129);
      expect(write).not.toHaveBeenCalled();
      current.resolve();
      await vi.waitFor(() => expect(writer.pendingBytes).toBe(0));
      expect(write).toHaveBeenCalledExactlyOnceWith(Uint8Array.of(13));
    } finally {
      writer.dispose();
      old.resolve();
      current.resolve();
    }
  });

  it("serializes zero-byte native controls until the PTY is detached", async () => {
    const control = deferredWrite();
    const current = deferredWrite();
    const writer = new BoundedPtyWriter(vi.fn());
    const pty = { id: 1, write: vi.fn(() => current.promise) };
    try {
      writer.attach(pty);
      writer.enqueue({ byteLength: 0, run: () => control.promise });
      writer.enqueue(Uint8Array.of(1));
      writer.attach(pty);
      expect(pty.write).not.toHaveBeenCalled();
      writer.detach();
      writer.attach(pty);
      expect(pty.write).toHaveBeenCalledExactlyOnceWith(Uint8Array.of(1));
      writer.enqueue(Uint8Array.of(2));
      control.resolve();
      await Promise.resolve();
      expect(writer.pendingBytes).toBe(2);
      expect(pty.write).toHaveBeenCalledOnce();
      current.resolve();
      await vi.waitFor(() => expect(writer.pendingBytes).toBe(0));
      expect(pty.write).toHaveBeenLastCalledWith(Uint8Array.of(2));
    } finally {
      writer.dispose();
      control.resolve();
      current.resolve();
    }
  });

  it("reports active write errors but ignores failures after disposal", async () => {
    const onError = vi.fn();
    const writer = new BoundedPtyWriter(onError);
    const error = new Error("write failed");
    const write = vi.fn(async () => {
      throw error;
    });
    writer.attach({ id: 1, write });
    writer.enqueue(Uint8Array.of(1));
    await Promise.resolve();
    expect(onError).toHaveBeenCalledExactlyOnceWith(error);
    writer.enqueue(Uint8Array.of(2));
    expect(write).toHaveBeenCalledTimes(2);
    writer.dispose();
    await Promise.resolve();
    expect(onError).toHaveBeenCalledOnce();
    expect(writer.pendingBytes).toBe(0);
  });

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

  it("reserves bounded space for native keys and adapted bytes behind a blocked paste", async () => {
    let finish = () => {};
    const blocked = new Promise<void>((resolve) => {
      finish = resolve;
    });
    const write = vi.fn((_bytes: Uint8Array) => blocked);
    const onError = vi.fn();
    const writer = new BoundedPtyWriter(onError);
    const key = vi.fn(async (_id: number) => {});
    try {
      writer.attach({ id: 1, write });
      expect(writer.enqueue(new Uint8Array(256 * 1024))).toBe(true);
      expect(writer.enqueue({ byteLength: 128, run: key }, true)).toBe(true);
      expect(writer.enqueue(Uint8Array.of(3), true)).toBe(true);
      expect(writer.enqueue(new Uint8Array(8 * 1024), true)).toBe(false);
      expect(onError).toHaveBeenCalledOnce();

      finish();
      await vi.waitFor(() => expect(writer.pendingBytes).toBe(0));
      expect(key).toHaveBeenCalledWith(1);
      expect(write).toHaveBeenLastCalledWith(Uint8Array.of(3));
      expect(key.mock.invocationCallOrder[0]).toBeLessThan(
        write.mock.invocationCallOrder.at(-1) ?? 0,
      );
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
