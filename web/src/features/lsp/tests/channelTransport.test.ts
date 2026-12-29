import { describe, expect, it, vi } from "vitest";
import { ChannelLspTransport } from "../channelTransport";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {} }));

type Native = ConstructorParameters<typeof ChannelLspTransport>[0];
const config = {
  command: "typescript-language-server",
  args: ["--stdio"],
  root: "/repo",
};

function server() {
  const spawn = vi.fn<Native["spawn"]>().mockResolvedValue(17);
  const send = vi.fn<Native["send"]>().mockResolvedValue(undefined);
  const kill = vi.fn<Native["kill"]>().mockResolvedValue(undefined);
  const transport = new ChannelLspTransport({ spawn, send, kill });
  const publish = (packet: Record<string, unknown>) => {
    const text = JSON.stringify({ jsonrpc: "2.0", ...packet });
    const [, messages] = spawn.mock.calls[0];
    messages.onmessage(new TextEncoder().encode(text).buffer);
    return text;
  };
  return { transport, spawn, send, kill, publish };
}

describe("language server channel transport", () => {
  it("replays early notifications and responses in order, consuming server requests once", async () => {
    const { transport, publish, send } = server();
    const starting = transport.start(config);
    const first = publish({
      method: "window/logMessage",
      params: { message: "準備" },
    });
    publish({ id: "init", method: "client/registerCapability" });
    expect(send).not.toHaveBeenCalled();
    await starting;
    const second = publish({ id: 8, result: { method: "nested" } });
    const received: string[] = [];
    transport.onMessage((text) => received.push(text));
    const third = publish({ method: "textDocument/publishDiagnostics" });
    expect(received).toEqual([first, second, third]);
    expect(send).toHaveBeenCalledExactlyOnceWith(17, expect.any(String));
    expect(JSON.parse(send.mock.calls[0][1])).toEqual({
      jsonrpc: "2.0",
      id: "init",
      result: null,
    });
  });

  it("replies to unknown requests without forwarding them for a second answer", async () => {
    const { transport, publish, send } = server();
    await transport.start(config);
    const received = vi.fn();
    transport.onMessage(received);
    publish({ id: 0, method: "example/extension" });
    expect(received).not.toHaveBeenCalled();
    expect(send).toHaveBeenCalledOnce();
    expect(JSON.parse(send.mock.calls[0][1])).toMatchObject({
      jsonrpc: "2.0",
      id: 0,
      error: { code: -32601 },
    });
  });

  it("reports a failed write and drops sends outside the session", async () => {
    const { transport, send } = server();
    const onError = vi.fn();
    transport.onError(onError);
    transport.send("before");
    await transport.start(config);
    send.mockRejectedValueOnce(new Error("broken pipe"));
    transport.send("during");
    await vi.waitFor(() => expect(onError).toHaveBeenCalledOnce());
    expect(onError.mock.calls[0][0].message).toContain("broken pipe");
    await transport.stop();
    transport.send("after");
    expect(send).toHaveBeenCalledExactlyOnceWith(17, "during");
  });

  it("records an early exit for a late close listener and skips a redundant kill", async () => {
    const { transport, spawn, kill } = server();
    const starting = transport.start(config);
    const info = { code: 1, stderrTail: "missing component", reason: null };
    const [, , exit] = spawn.mock.calls[0];
    exit.onmessage(info);
    await starting;
    const onClose = vi.fn();
    transport.onClose(onClose);
    expect(onClose).toHaveBeenCalledOnce();
    expect(transport.exitInfo).toEqual(info);
    await transport.stop();
    expect(kill).not.toHaveBeenCalled();
  });

  it("stops the session that is still starting and discards queued messages", async () => {
    const { transport, spawn, kill, publish, send } = server();
    spawn.mockResolvedValueOnce(0);
    const received = vi.fn();
    transport.onMessage(received);
    const starting = transport.start(config);
    publish({ method: "window/logMessage" });
    const first = transport.stop();
    const second = transport.stop();
    publish({ id: 8, method: "workspace/configuration" });
    expect(kill).not.toHaveBeenCalled();
    await Promise.all([starting, first, second]);
    publish({ method: "textDocument/publishDiagnostics" });
    expect(kill).toHaveBeenCalledExactlyOnceWith(0);
    expect(received).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
    expect(first).toBe(second);
  });

  it("does not replace a session in flight or reopen a stopped channel", async () => {
    const { transport, spawn, kill } = server();
    const starting = transport.start(config);
    await expect(transport.start(config)).rejects.toThrow("already started");
    await starting;
    await transport.stop();
    await expect(transport.start(config)).rejects.toThrow("closed");
    expect(spawn).toHaveBeenCalledOnce();
    expect(kill).toHaveBeenCalledExactlyOnceWith(17);
  });

  it("notifies a late close listener once if exit races with stop", async () => {
    const { transport, spawn, kill } = server();
    const starting = transport.start(config);
    const stopping = transport.stop();
    const onClose = vi.fn();
    transport.onClose(onClose);
    const [, , exit] = spawn.mock.calls[0];
    exit.onmessage({ code: 0, stderrTail: "", reason: null });
    await Promise.all([starting, stopping]);
    expect(onClose).toHaveBeenCalledOnce();
    expect(kill).not.toHaveBeenCalled();
  });

  it("reports a failed spawn to the starter without failing a pending stop", async () => {
    const { transport, spawn, kill } = server();
    spawn.mockRejectedValueOnce(new Error("not installed"));
    const starting = transport.start(config);
    const stopping = transport.stop();
    await expect(starting).rejects.toThrow("not installed");
    await expect(stopping).resolves.toBeUndefined();
    expect(kill).not.toHaveBeenCalled();
  });

  it("shares an in-flight stop and allows retry after a failed kill", async () => {
    const { transport, kill } = server();
    await transport.start(config);
    kill.mockRejectedValueOnce(new Error("busy"));
    const first = transport.stop();
    expect(transport.stop()).toBe(first);
    await expect(first).rejects.toThrow("busy");
    await transport.stop();
    await transport.stop();
    expect(kill.mock.calls).toEqual([[17], [17]]);
  });
});
