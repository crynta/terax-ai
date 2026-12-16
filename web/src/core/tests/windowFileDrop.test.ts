import { beforeEach, expect, it, vi } from "vitest";
import { listenWindowFileDrop } from "../windowFileDrop";

const { listen } = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: listen }),
}));

beforeEach(() => listen.mockReset());

it("shares one window listener across targets and disposes a late registration", async () => {
  const detach = vi.fn();
  let resolve!: (callback: () => void) => void;
  listen.mockReturnValue(
    new Promise((done) => {
      resolve = done;
    }),
  );
  const terminal = vi.fn(),
    explorer = vi.fn();
  const offTerminal = listenWindowFileDrop(terminal, vi.fn());
  const offExplorer = listenWindowFileDrop(explorer, vi.fn());
  expect(listen).toHaveBeenCalledOnce();
  offExplorer();
  listen.mock.calls[0][0]({ payload: { type: "leave" } });
  expect(terminal).toHaveBeenCalledOnce();
  expect(explorer).not.toHaveBeenCalled();
  offTerminal();
  resolve(detach);
  await vi.waitFor(() => expect(detach).toHaveBeenCalledOnce());
});

it("reuses a pending registration across complete subscriber turnover", async () => {
  const detach = vi.fn();
  let resolve!: (callback: () => void) => void;
  listen.mockReturnValue(
    new Promise((done) => {
      resolve = done;
    }),
  );
  const original = vi.fn();
  listenWindowFileDrop(original, vi.fn())();
  const replacement = vi.fn();
  const unsubscribe = listenWindowFileDrop(replacement, vi.fn());
  resolve(detach);
  await Promise.resolve();
  expect(detach).not.toHaveBeenCalled();
  expect(listen).toHaveBeenCalledOnce();
  listen.mock.calls[0][0]({ payload: { type: "leave" } });
  expect(original).not.toHaveBeenCalled();
  expect(replacement).toHaveBeenCalledWith({ type: "leave" });
  unsubscribe();
  await vi.waitFor(() => expect(detach).toHaveBeenCalledOnce());
});

it("reports registration failure only to live subscribers and can register again", async () => {
  const offline = new Error("Native event registration failed");
  const detach = vi.fn();
  listen.mockRejectedValueOnce(offline).mockResolvedValueOnce(detach);
  const disposed = vi.fn(),
    live = vi.fn();
  listenWindowFileDrop(vi.fn(), disposed)();
  const offLive = listenWindowFileDrop(vi.fn(), live);
  await vi.waitFor(() => expect(live).toHaveBeenCalledExactlyOnceWith(offline));
  expect(disposed).not.toHaveBeenCalled();
  offLive();
  const offRecovered = listenWindowFileDrop(vi.fn(), vi.fn());
  expect(listen).toHaveBeenCalledTimes(2);
  offRecovered();
  await vi.waitFor(() => expect(detach).toHaveBeenCalledOnce());
});
