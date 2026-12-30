import { describe, expect, it, vi } from "vitest";
import {
  initializeTerminalCore,
  NativeTerminalInitializationError,
} from "../initializeTerminalCore";

describe("terminal core initialization", () => {
  const current = () => true;
  const failure = new NativeTerminalInitializationError(
    "native VT unavailable",
  );

  it("starts only the selected core when it succeeds", async () => {
    for (const preferred of ["native", "adapted"] as const) {
      const start = vi.fn().mockResolvedValue(undefined);
      const fallback = vi.fn();
      await initializeTerminalCore(preferred, start, current, fallback);
      expect(start).toHaveBeenCalledExactlyOnceWith(preferred);
      expect(fallback).not.toHaveBeenCalled();
    }
  });

  it("falls back once for a native initialization failure and leaves other panes on native", async () => {
    const first = vi
      .fn()
      .mockRejectedValueOnce(failure)
      .mockResolvedValueOnce(undefined);
    const second = vi.fn().mockResolvedValue(undefined);
    const fallback = vi.fn();
    await initializeTerminalCore("native", first, current, fallback);
    await initializeTerminalCore("native", second, current, fallback);
    expect(first.mock.calls).toEqual([["native"], ["adapted"]]);
    expect(second).toHaveBeenCalledExactlyOnceWith("native");
    expect(fallback).toHaveBeenCalledExactlyOnceWith(failure);
  });

  it.each(["retained", "adapted"] as const)(
    "can start a fresh terminal after the retained shell exits (%s)",
    async (preferred) => {
      const start = vi.fn();
      if (preferred === "adapted")
        start.mockRejectedValueOnce("This pane still has a native terminal");
      const failedOpen = NativeTerminalInitializationError.fromPtyOpen(
        "native terminal initialization failed: model unavailable",
      );
      start.mockRejectedValueOnce(failedOpen).mockResolvedValueOnce(undefined);
      const fallback = vi.fn();

      await initializeTerminalCore(preferred, start, current, fallback);

      expect(start.mock.calls).toEqual([
        ...(preferred === "adapted" ? [["adapted"]] : []),
        ["native"],
        ["adapted"],
      ]);
      expect(fallback).toHaveBeenLastCalledWith(failedOpen);
    },
  );

  it("keeps a live terminal when both cores fail during retry", async () => {
    const start = vi
      .fn()
      .mockRejectedValueOnce(failure)
      .mockRejectedValueOnce("This pane still has a native terminal");
    const fallback = vi.fn();
    await expect(
      initializeTerminalCore("retained", start, current, fallback),
    ).rejects.toThrow("close the pane to stop it");
    expect(start.mock.calls).toEqual([["native"], ["adapted"]]);
    expect(fallback).toHaveBeenLastCalledWith("retained");
  });

  it("skips the fallback when the pane closed or changed", async () => {
    const start = vi.fn().mockRejectedValue(failure);
    const fallback = vi.fn();
    await initializeTerminalCore("native", start, () => false, fallback);
    expect(start).toHaveBeenCalledExactlyOnceWith("native");
    expect(fallback).not.toHaveBeenCalled();
  });

  it("reports an ordinary startup failure without retrying", async () => {
    const shellError = new Error("shell unavailable");
    const start = vi.fn().mockRejectedValue(shellError);
    const fallback = vi.fn();
    await expect(
      initializeTerminalCore("native", start, current, fallback),
    ).rejects.toBe(shellError);
    expect(start).toHaveBeenCalledExactlyOnceWith("native");
    expect(fallback).not.toHaveBeenCalled();
  });

  it("reports a failed fallback without retrying again", async () => {
    const adaptedError = new Error("WASM unavailable");
    const start = vi
      .fn()
      .mockRejectedValueOnce(failure)
      .mockRejectedValueOnce(adaptedError);
    const fallback = vi.fn();
    await expect(
      initializeTerminalCore("native", start, current, fallback),
    ).rejects.toBe(adaptedError);
    expect(start.mock.calls).toEqual([["native"], ["adapted"]]);
    expect(fallback).toHaveBeenCalledExactlyOnceWith(failure);
  });
});
