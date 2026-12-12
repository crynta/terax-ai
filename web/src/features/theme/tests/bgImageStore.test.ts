import { afterEach, expect, it, vi } from "vitest";
import { deleteBgImage } from "../bgImageStore";

afterEach(() => {
  vi.unstubAllGlobals();
});

it("rejects background cleanup if the transaction aborts after the delete request", async () => {
  const remove = vi.fn();
  const tx = {
    error: new DOMException("Write cancelled", "AbortError"),
    objectStore: () => ({ delete: remove }),
    onabort: null as (() => void) | null,
  };
  vi.stubGlobal("indexedDB", {
    open() {
      const request = {
        result: { transaction: () => tx },
        onsuccess: null as (() => void) | null,
      };
      queueMicrotask(() => request.onsuccess?.());
      return request;
    },
  });
  const deletion = deleteBgImage("old");
  await vi.waitFor(() => expect(remove).toHaveBeenCalledWith("old"));
  // A commit can abort without any request error.
  expect(tx.onabort).toBeTypeOf("function");
  tx.onabort?.();
  await expect(deletion).rejects.toBe(tx.error);
});
