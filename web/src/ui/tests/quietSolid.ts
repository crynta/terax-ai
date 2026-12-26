import { DEV, flush } from "solid-js";
import { expect, vi } from "vitest";

/** Exercise the published component with the browser development runtime. */
export async function quietSolid(run: () => void | Promise<void>) {
  expect(DEV).toBeDefined();
  const diagnostics: unknown[] = [];
  const capture = (...args: unknown[]) => diagnostics.push(args);
  const warn = vi.spyOn(console, "warn").mockImplementation(capture);
  const error = vi.spyOn(console, "error").mockImplementation(capture);
  const onError = (event: ErrorEvent) => capture(event.error ?? event.message);
  const onRejection = (event: PromiseRejectionEvent) => capture(event.reason);
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  try {
    await run();
    flush();
    await new Promise((resolve) => setTimeout(resolve, 0));
  } finally {
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
    warn.mockRestore();
    error.mockRestore();
    expect(diagnostics).toEqual([]);
  }
}
