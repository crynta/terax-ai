import { PtyOutputHub } from "@/features/terminal/lib/PtyOutputHub";
import { createPtyBridge } from "@/features/terminal/lib/ptyBridge";
import { expect, it, vi } from "vitest";

it("retries a rejected PTY close without releasing its handlers twice", async () => {
  const stream = vi
    .spyOn(PtyOutputHub.prototype, "ensureStream")
    .mockResolvedValue();
  const close = vi
    .fn(async () => {})
    .mockRejectedValueOnce(new Error("IPC unavailable"));
  const clearAgentActivity = vi.fn();
  const open = createPtyBridge({
    ipc: {
      open: async () => 42,
      streamOpen: vi.fn(),
      resize: vi.fn(),
      setColors: vi.fn(),
      close,
    },
    getWorkspace: () => ({ kind: "local" }),
    ensureAgentActivity: async () => {},
    clearAgentActivity,
    showOutputPaused: vi.fn(),
  });
  try {
    const pty = await open(80, 24, { onData: vi.fn() });
    const first = pty.close();
    const concurrent = pty.close();
    await expect(first).rejects.toThrow("IPC unavailable");
    await expect(concurrent).rejects.toThrow("IPC unavailable");
    expect(close).toHaveBeenCalledExactlyOnceWith(42);

    await pty.close();
    await pty.close();
    expect(close.mock.calls).toEqual([[42], [42]]);
    expect(clearAgentActivity).toHaveBeenCalledExactlyOnceWith(42);
  } finally {
    stream.mockRestore();
  }
});
