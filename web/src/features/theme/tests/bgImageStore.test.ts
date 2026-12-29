import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

function imageStore(blocked = false) {
  const remove = vi.fn();
  const put = vi.fn();
  const tx = {
    error: null as DOMException | null,
    objectStore: () => ({ delete: remove, put }),
    onabort: null as (() => void) | null,
    onerror: null as (() => void) | null,
    oncomplete: null as (() => void) | null,
  };
  const db = {
    transaction: () => tx,
    close: vi.fn(),
    onversionchange: null as (() => void) | null,
  };
  const open = vi.fn(() => {
    const request = {
      result: db,
      onsuccess: null as (() => void) | null,
      onblocked: null as (() => void) | null,
    };
    queueMicrotask(() => {
      if (blocked) request.onblocked?.();
      else request.onsuccess?.();
    });
    return request;
  });
  vi.stubGlobal("indexedDB", { open });
  return { remove, put, tx, db, open };
}

it("rejects cleanup if the transaction aborts after the delete request", async () => {
  const { remove, tx } = imageStore();
  const { deleteBgImage } = await import("../bgImageStore");
  const deletion = deleteBgImage("old");
  await vi.waitFor(() => expect(remove).toHaveBeenCalledWith("old"));
  tx.error = new DOMException("Write cancelled", "AbortError");
  expect(tx.onabort).toBeTypeOf("function");
  tx.onabort?.();
  await expect(deletion).rejects.toBe(tx.error);
});

it.each([
  [null, "Could not save the background image. Try again."],
  [new DOMException("Full", "QuotaExceededError"), "Not enough storage"],
] as const)(
  "reports a failed background commit (%s)",
  async (error, message) => {
    const { put, tx } = imageStore();
    const { importBgImageFromFile } = await import("../bgImageStore");
    const image = new File(["frame"], "sample.gif", { type: "image/gif" });
    const save = importBgImageFromFile(image);
    await vi.waitFor(() => expect(put).toHaveBeenCalledOnce());
    // A request error bubbles before the transaction exposes its final error.
    if (error) tx.onerror?.();
    tx.error = error;
    tx.onabort?.();
    await expect(save).rejects.toMatchObject({
      message: expect.stringContaining(message),
    });
  },
);

it("reopens after another window resets the image database", async () => {
  const { db, open, tx } = imageStore();
  const { deleteBgImage } = await import("../bgImageStore");
  for (const id of ["old", "new"]) {
    const deletion = deleteBgImage(id);
    await vi.waitFor(() => expect(tx.oncomplete).toBeTypeOf("function"));
    tx.oncomplete?.();
    await deletion;
    tx.oncomplete = null;
    db.onversionchange?.();
  }
  expect(db.close).toHaveBeenCalledTimes(2);
  expect(open).toHaveBeenCalledTimes(2);
});

it("closes a blocked connection that succeeds after rejection", async () => {
  const { db, open } = imageStore(true);
  const { deleteBgImage } = await import("../bgImageStore");
  await expect(deleteBgImage("old")).rejects.toThrow("blocked");
  open.mock.results[0].value.onsuccess?.();
  expect(db.close).toHaveBeenCalledOnce();
});

async function pngWithAnimationControl() {
  const { File } = await import("node:buffer");
  return new File(
    [
      new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]),
      new Uint8Array([0, 0, 16, 0]),
      "tEXt",
      new Uint8Array(4100),
      new Uint8Array([0, 0, 0, 8]),
      "acTL",
      new Uint8Array(12),
    ],
    "animated.png",
    { type: "image/png" },
  ) as unknown as globalThis.File;
}

it("preserves an APNG after a large ancillary chunk", async () => {
  const { put, tx } = imageStore();
  const { importBgImageFromFile } = await import("../bgImageStore");
  const close = vi.fn();
  vi.stubGlobal("createImageBitmap", vi.fn().mockResolvedValue({ close }));
  const png = await pngWithAnimationControl();
  const result = importBgImageFromFile(png);
  await vi.waitFor(() => expect(put).toHaveBeenCalledOnce());
  expect(createImageBitmap).toHaveBeenCalledWith(png);
  expect(close).toHaveBeenCalledBefore(put);
  tx.oncomplete?.();
  const { blob } = await result;
  expect(blob.type).toBe("image/apng");
  expect(blob.size).toBe(png.size);
});

it("rejects an undecodable animated PNG before storage", async () => {
  const { open } = imageStore();
  const { importBgImageFromFile } = await import("../bgImageStore");
  vi.stubGlobal("createImageBitmap", vi.fn().mockRejectedValue(new Error()));
  const png = await pngWithAnimationControl();
  await expect(importBgImageFromFile(png)).rejects.toThrow(
    "This image couldn't be decoded.",
  );
  expect(open).not.toHaveBeenCalled();
});
