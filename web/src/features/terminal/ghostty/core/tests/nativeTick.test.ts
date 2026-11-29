import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { registerNativeTick } from "../nativeTick";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

describe("native presentation ticks", () => {
  const command = vi.mocked(invoke);

  beforeEach(() => {
    command.mockReset();
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("batches dirty panes and keeps a coalesced refresh request", async () => {
    command.mockResolvedValue(undefined);
    const first = registerNativeTick(1, vi.fn());
    const second = registerNativeTick(2, vi.fn());
    first.request();
    first.request(true);
    first.request();
    second.request();
    expect(command).not.toHaveBeenCalled();
    await Promise.resolve();
    expect(command).toHaveBeenCalledExactlyOnceWith("pty_native_tick", {
      ids: [1, 2],
      refresh: [1],
    });
    first.dispose();
    second.dispose();
  });

  it("reports persistent failures and cancels retries when a pane closes", async () => {
    const error = new Error("native tick unavailable");
    command.mockRejectedValue(error);
    const report = vi.fn();
    const cancelled = vi.fn();
    const first = registerNativeTick(1, report);
    const second = registerNativeTick(2, cancelled);
    first.request();
    second.request();
    await vi.advanceTimersByTimeAsync(0);
    second.dispose();
    await vi.advanceTimersByTimeAsync(150);
    expect(command).toHaveBeenCalledTimes(3);
    expect(command).toHaveBeenLastCalledWith("pty_native_tick", {
      ids: [1],
      refresh: [],
    });
    expect(report).toHaveBeenCalledExactlyOnceWith(error);
    expect(cancelled).not.toHaveBeenCalled();
    first.dispose();
  });

  it("drops queued work if a pane closes before the batch", async () => {
    const pane = registerNativeTick(1, vi.fn());
    pane.request();
    pane.dispose();
    await Promise.resolve();
    expect(command).not.toHaveBeenCalled();
  });
});
