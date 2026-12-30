import type { PtyOutputReceiver } from "@/features/terminal/lib/PtyOutputReceiver";
import { SshWorkspace } from "@/features/terminal/ssh/workspace";
import type { GhosttyTerminalEvent } from "@terax/ghostty-core/protocol";
import { beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  open: vi.fn(),
  update: vi.fn(),
  write: vi.fn(),
  ensure: vi.fn(),
  attach: vi.fn(),
  detach: vi.fn(),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    sshTerminalOpen: mocks.open,
    sshTerminalUpdate: mocks.update,
    ptyStreamOpen: vi.fn(),
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.write }));
vi.mock("@/features/terminal/lib/ptyBridge", () => ({
  outputHub: () => ({
    ensureStream: mocks.ensure,
    streamToken: Uint8Array.of(1, 2, 3, 4, 0, 0, 0, 0),
    register: mocks.attach,
    unregister: mocks.detach,
  }),
}));

const target = { host: "dev", root: "/project" };
const stream = "0000000004030201";
const confirm = async () => true;
const view = () => ({
  cols: 80,
  rows: 24,
  onData:
    vi.fn<
      (_: Uint8Array, report: (event: GhosttyTerminalEvent) => void) => void
    >(),
  onDirectory: vi.fn(),
  onExit: vi.fn(),
  onStatus: vi.fn(),
});

beforeEach(() => {
  vi.resetAllMocks();
  mocks.open.mockResolvedValue(7);
  mocks.attach.mockReturnValue({ progress: vi.fn() });
});

it("does no work before confirmation, including on reconnect", async () => {
  const workspace = new SshWorkspace(target);
  const pane = view();
  const reject = vi.fn(async () => false);
  await workspace.connect(reject, pane);
  expect(reject).toHaveBeenCalledWith(target);
  expect(mocks.ensure).not.toHaveBeenCalled();
  expect(mocks.open).not.toHaveBeenCalled();
  await workspace.connect(confirm, pane);
  mocks.attach.mock.calls[0][2](255);
  expect(workspace.clientRunning).toBe(false);
  expect(pane.onExit).toHaveBeenCalledWith(255);
  expect(mocks.detach).toHaveBeenCalledWith(7);
  await workspace.connect(reject, pane);
  expect(mocks.open).toHaveBeenCalledTimes(1);
});

it("releases a client that finishes opening after its tab closes", async () => {
  const workspace = new SshWorkspace(target);
  let finish!: (id: number) => void;
  mocks.open.mockReturnValueOnce(
    new Promise<number>((resolve) => {
      finish = resolve;
    }),
  );
  const opening = workspace.connect(confirm, view());
  await vi.waitFor(() => expect(mocks.open).toHaveBeenCalled());
  await workspace.disconnect();
  const next = await workspace.connect(confirm, view());
  finish(8);
  expect(await opening).toBeUndefined();
  expect(mocks.update).toHaveBeenCalledWith(
    { id: 8, stream },
    { kind: "close" },
  );
  expect(next?.id).toBe(7);
  expect(workspace.clientRunning).toBe(true);
  expect(mocks.attach).toHaveBeenCalledTimes(1);
  await workspace.disconnect();
});

it("writes once and gives the replacement shell its own input and resize calls", async () => {
  const workspace = new SshWorkspace(target);
  const original = await workspace.connect(confirm, view());
  expect(mocks.open).toHaveBeenCalledWith(
    stream,
    "dev",
    "/project",
    80,
    24,
    null,
  );
  mocks.write.mockRejectedValueOnce(new Error("closed"));
  await expect(original?.write("pwd\r")).rejects.toThrow("closed");
  mocks.attach.mock.calls[0][2](255);
  mocks.open.mockResolvedValueOnce(9);
  const next = await workspace.connect(confirm, view());
  await expect(original?.write("later")).rejects.toThrow("ended");
  await original?.resize(1, 1);
  await original?.close();
  expect(mocks.write).toHaveBeenCalledTimes(1);
  expect(mocks.update).not.toHaveBeenCalled();
  await next?.write("é");
  expect(mocks.write).toHaveBeenLastCalledWith(
    "ssh_terminal_write",
    new TextEncoder().encode("é"),
    { headers: { "x-pty-id": "9", "x-pty-stream": stream } },
  );
  await next?.resize(100, 30);
  expect(mocks.update).toHaveBeenCalledWith(
    { id: 9, stream },
    { kind: "resize", cols: 100, rows: 30 },
  );
  await next?.close();
  await next?.close();
  expect(mocks.update).toHaveBeenCalledTimes(2);
});

it("keeps folder reports inside the selected project, separate from authority", async () => {
  const workspace = new SshWorkspace(target);
  const pane = view();
  await workspace.connect(confirm, pane);
  const receiver: PtyOutputReceiver = mocks.attach.mock.calls[0][1];
  receiver.receive(Uint8Array.of(120));
  await vi.waitFor(() => expect(pane.onData).toHaveBeenCalled());
  const report = pane.onData.mock.calls[0][1];
  const pwd = (path: string) =>
    report({ type: "pwd", uri: `file://remote${path}` });
  pwd("/project/src%20one");
  for (const path of [
    "/project2",
    "/project/../other",
    "/project/%2e%2e/key",
    "/project/%5Cfiles",
    "/project/%0aline",
    "/project/%E2%80%AE",
    "/project/%",
    "/project/file?query",
    "/project//a",
    "/not-project",
  ])
    pwd(path);
  report({ type: "end-of-input" });
  pwd("/project/from-command");
  report({ type: "prompt-start" });
  pwd("/project/sub");
  report({ type: "clipboard", selection: "c", data: btoa("ignore") });
  expect(pane.onDirectory.mock.calls).toEqual([
    ["/project/src one"],
    ["/project/sub"],
  ]);
  expect(workspace.destination).toEqual(target);
  await workspace.disconnect();
  pwd("/project/late");
  expect(pane.onDirectory).toHaveBeenCalledTimes(2);
});

it("closes a newly spawned client if attaching its output fails", async () => {
  const workspace = new SshWorkspace(target);
  mocks.attach.mockImplementationOnce(() => {
    throw new Error("no receiver");
  });
  await expect(workspace.connect(confirm, view())).rejects.toThrow(
    "no receiver",
  );
  expect(mocks.update).toHaveBeenCalledWith(
    { id: 7, stream },
    { kind: "close" },
  );
  expect(workspace.clientRunning).toBe(false);
});

it("requires a fresh confirmation after closing a pending prompt", async () => {
  const workspace = new SshWorkspace(target);
  let finish!: (accepted: boolean) => void;
  const opening = workspace.connect(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
    view(),
  );
  await expect(workspace.connect(confirm, view())).rejects.toThrow(
    "already open",
  );
  await workspace.disconnect();
  finish(true);
  expect(await opening).toBeUndefined();
  expect(mocks.open).not.toHaveBeenCalled();
});
