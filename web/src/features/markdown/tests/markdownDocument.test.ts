import { createRoot, createSignal, flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ReadResult } from "@/core/commands";
import { createMarkdownDocument } from "../markdownDocument";

type Payload = { paths: string[] } | { path: string };
const native = vi.hoisted(() => ({
  listen: vi.fn(),
  read: vi.fn(),
  add: vi.fn(),
  remove: vi.fn(),
  canonicalize: vi.fn(),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({ listen: native.listen }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    fsReadFile: native.read,
    fsWatchAdd: native.add,
    fsWatchRemove: native.remove,
    fsCanonicalize: native.canonicalize,
  },
}));

const path = "/alias/readme.md";
const workspace = { kind: "wsl", distro: "Ubuntu" } as const;
const listeners = new Map<string, (event: { payload: Payload }) => void>();
const stopListening = vi.fn();
let close: () => void;
const text = (content: string): ReadResult => ({
  kind: "text",
  content,
  size: content.length,
  mtime: 0,
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

const tick = async () => {
  await vi.advanceTimersByTimeAsync(0);
  flush();
};

function mount() {
  const [visible, setVisible] = createSignal(true);
  const status = createRoot((dispose) => {
    close = dispose;
    return createMarkdownDocument(
      () => path,
      visible,
      () => workspace,
    );
  });
  flush();
  return { status, setVisible };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetAllMocks();
  listeners.clear();
  native.listen.mockImplementation(async (event: string, callback) => {
    listeners.set(event, callback);
    return stopListening;
  });
  native.read.mockResolvedValue(text("first"));
  native.add.mockResolvedValue(null);
  native.remove.mockResolvedValue(null);
  native.canonicalize.mockResolvedValue("/actual/readme.md");
  close = () => {};
});

afterEach(() => {
  close();
  vi.useRealTimers();
});

describe("watched Markdown documents", () => {
  it("subscribes to both events before watch registration and reads after the watch", async () => {
    const secondListener = deferred<() => void>();
    native.listen.mockImplementationOnce(() => secondListener.promise);
    const watching = deferred<null>();
    native.add.mockReturnValue(watching.promise);
    const { status } = mount();

    await tick();
    expect(native.listen.mock.calls.map(([event]) => event)).toEqual([
      "fs:changed",
      "fs:file-written",
    ]);
    expect(native.add).not.toHaveBeenCalled();
    secondListener.resolve(stopListening);

    await tick();
    expect(native.add).toHaveBeenCalledWith(["/alias"], [path], workspace);
    expect(native.read).not.toHaveBeenCalled();
    watching.resolve(null);

    await tick();
    expect(native.read).toHaveBeenCalledWith(path, workspace, null);
    expect(status()).toEqual({ kind: "ready", content: "first" });
  });

  it("coalesces canonical WSL changes, catches up on show, and retains text on failed reload", async () => {
    const { status, setVisible } = mount();
    await tick();

    setVisible(false);
    flush();
    native.read.mockResolvedValueOnce(text("next"));
    listeners.get("fs:changed")?.({
      payload: { paths: ["\\\\wsl.localhost\\Ubuntu\\actual\\readme.md"] },
    });
    await vi.advanceTimersByTimeAsync(200);
    expect(native.read).toHaveBeenCalledTimes(1);

    setVisible(true);
    flush();
    await tick();
    expect(status()).toEqual({ kind: "ready", content: "next" });

    native.read.mockRejectedValueOnce("atomic write");
    listeners.get("fs:file-written")?.({ payload: { path } });
    listeners.get("fs:file-written")?.({ payload: { path } });
    await vi.advanceTimersByTimeAsync(150);
    flush();
    expect(native.read).toHaveBeenCalledTimes(3);
    expect(status()).toEqual({ kind: "ready", content: "next" });
  });

  it("ignores an older read that finishes after a newer snapshot", async () => {
    const older = deferred<ReadResult>();
    native.read
      .mockReturnValueOnce(older.promise)
      .mockResolvedValueOnce(text("latest"));
    const { status } = mount();
    await tick();

    listeners.get("fs:file-written")?.({ payload: { path } });
    await vi.advanceTimersByTimeAsync(150);
    flush();
    expect(status()).toEqual({ kind: "ready", content: "latest" });

    older.resolve(text("older"));
    await tick();
    expect(status()).toEqual({ kind: "ready", content: "latest" });
  });

  it("reads through a watch registration failure without removing an unacquired watch", async () => {
    native.add.mockRejectedValueOnce("watch unavailable");
    const { status } = mount();
    await tick();
    expect(status()).toEqual({ kind: "ready", content: "first" });

    close();
    close = () => {};
    await tick();
    expect(native.remove).not.toHaveBeenCalled();
  });

  it("releases a watch whose registration completes after close", async () => {
    const watching = deferred<null>();
    native.add.mockReturnValue(watching.promise);
    mount();
    await tick();

    expect(native.add).toHaveBeenCalledOnce();
    close();
    close = () => {};
    expect(stopListening).toHaveBeenCalledTimes(2);
    expect(native.remove).not.toHaveBeenCalled();

    watching.resolve(null);
    await tick();
    expect(native.remove).toHaveBeenCalledExactlyOnceWith(
      ["/alias"],
      [path],
      workspace,
    );
    expect(native.read).not.toHaveBeenCalled();
  });

  it("releases a listener that finishes attaching after close without starting a watch", async () => {
    const attaching = deferred<() => void>();
    native.listen.mockImplementationOnce(() => attaching.promise);
    mount();
    await tick();
    close();
    close = () => {};

    attaching.resolve(stopListening);
    await tick();
    expect(stopListening).toHaveBeenCalledTimes(2);
    expect(native.add).not.toHaveBeenCalled();
  });
});
