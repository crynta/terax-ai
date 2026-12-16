import { createRoot, createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { installControlBridge } from "../bridge";

const mocks = vi.hoisted(() => ({
  listen: vi.fn(),
  controlFrontendReady: vi.fn(),
  workspaceCommand: vi.fn(),
  controlRespond: vi.fn(),
  getCurrentWindow: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: mocks.getCurrentWindow,
}));

it("waits for workspace readiness, routes commands to their caller space, and cleans up", async () => {
  let resolveListener!: (unlisten: () => void) => void;
  const pending = new Promise<() => void>((resolve) => {
    resolveListener = resolve;
  });
  mocks.listen.mockReturnValue(pending);
  mocks.workspaceCommand.mockResolvedValue(17);
  mocks.controlRespond.mockResolvedValue(true);
  const [ready, setReady] = createSignal(false);
  const navigate = vi.fn();
  const dispose = createRoot((stop) => {
    installControlBridge({ ready, navigate });
    return stop;
  });
  try {
    flush();
    expect(mocks.listen).not.toHaveBeenCalled();
    setReady(true);
    flush();
    expect(mocks.listen).toHaveBeenCalledWith(
      "terax:control-request",
      expect.any(Function),
    );
    expect(mocks.controlFrontendReady).not.toHaveBeenCalled();
    const unlisten = vi.fn();
    resolveListener(unlisten);
    await vi.waitFor(() =>
      expect(mocks.controlFrontendReady).toHaveBeenCalledWith(true),
    );

    const context = {
      window_id: "main",
      space_id: "background",
      tab_id: 11,
      pane_id: 12,
      source: "caller",
    };
    const send = (id: string, method: string, params: unknown) =>
      mocks.listen.mock.calls[0][1]({
        payload: { id, method, params, context },
      });

    send("identify", "identify", {});
    await vi.waitFor(() =>
      expect(mocks.controlRespond).toHaveBeenCalledWith("identify", {
        ok: true,
        result: context,
      }),
    );
    send("open", "open", { path: "/workspace/file.ts", line: 5, focus: false });
    await vi.waitFor(() =>
      expect(mocks.controlRespond).toHaveBeenCalledWith("open", {
        ok: true,
        result: {
          path: "/workspace/file.ts",
          line: 5,
          tab_id: 17,
          space_id: "background",
          focus_requested: false,
          focused: false,
        },
      }),
    );
    expect(mocks.workspaceCommand).toHaveBeenCalledWith({
      kind: "openTab",
      spaceId: "background",
      activate: false,
      tab: { kind: "editor", path: "/workspace/file.ts", pin: true },
    });
    expect(navigate).toHaveBeenCalledWith(17, 5, false);
    expect(mocks.getCurrentWindow).not.toHaveBeenCalled();

    send("invalid", "open", { path: "/workspace/file.ts", column: 4 });
    await vi.waitFor(() =>
      expect(mocks.controlRespond).toHaveBeenCalledWith("invalid", {
        ok: false,
        error: {
          code: "unsupported_parameter",
          message: "column targeting is not supported yet",
        },
      }),
    );
    expect(mocks.workspaceCommand).toHaveBeenCalledTimes(1);

    setReady(false);
    flush();
    await vi.waitFor(() =>
      expect(mocks.controlFrontendReady).toHaveBeenLastCalledWith(false),
    );
    expect(unlisten).toHaveBeenCalledOnce();
  } finally {
    dispose();
  }
});
