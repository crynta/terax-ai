import { beforeEach, describe, expect, it, type Mock, vi } from "vitest";
import type { UIMessage } from "@ai-sdk/react";

const invoke = vi.hoisted(() => vi.fn());
const runAgentStream = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@/modules/settings/store", () => ({ setLastWslDistro: vi.fn() }));
vi.mock("./agent", () => ({ runAgentStream }));

import type { WorkspaceEnv } from "@/modules/workspace";
import type { ProviderKeys } from "./keyring";
import type { BaseToolContext } from "./runContext";
import { createContextAwareTransport } from "./transport";

const user = { id: "u", role: "user", parts: [{ type: "text", text: "hi" }] };
const assistant = { id: "a", role: "assistant", parts: [] };

type Command = (args: unknown) => Promise<unknown>;
const commands: Record<string, Mock<Command>> = {
  fs_canonicalize: vi.fn<Command>(),
  fs_read_project_memory: vi.fn<Command>(),
};

function makeTransport(getEnv: () => WorkspaceEnv, root: string | null) {
  return createContextAwareTransport({
    getKeys: () => ({}) as ProviderKeys,
    toolContext: { readCache: new Map() } as unknown as BaseToolContext,
    getEnv,
    getModelId: () => "m",
    getCustomInstructions: () => "",
    getAgentPersona: () => null,
    getLive: () => ({
      cwd: root,
      terminalPrivate: false,
      workspaceRoot: root,
      activeFile: null,
    }),
  });
}

function lastRun() {
  return runAgentStream.mock.calls[runAgentStream.mock.calls.length - 1]?.[0];
}

function callsTo(command: string) {
  return invoke.mock.calls.filter((c) => c[0] === command);
}

beforeEach(() => {
  invoke.mockReset();
  for (const fn of Object.values(commands)) fn.mockReset();
  invoke.mockImplementation((command: string, args: unknown) =>
    commands[command] ? commands[command](args) : Promise.resolve({}),
  );
  runAgentStream.mockReset();
  runAgentStream.mockResolvedValue({ toUIMessageStream: () => ({}) });
});

describe("transport run env binding", () => {
  it("approval continuation keeps the env of the originating turn", async () => {
    const wsl: WorkspaceEnv = { kind: "wsl", distro: "Ubuntu" };
    let active: WorkspaceEnv = wsl;
    const transport = makeTransport(() => active, null);

    await transport.sendMessages({ messages: [user] as UIMessage[] });
    active = { kind: "local" };
    await transport.sendMessages({
      messages: [user, assistant] as UIMessage[],
    });

    const [first, second] = runAgentStream.mock.calls.map((c) => c[0]);
    expect(first.toolContext.env).toEqual(wsl);
    expect(second.toolContext.env).toEqual(wsl);
    expect(transport.getRunEnv()).toEqual(wsl);
    await second.toolContext.native.writeFile("/home/u/a.txt", "x");
    const call = invoke.mock.calls.find((c) => c[1]?.workspace);
    expect(call?.[1].workspace).toEqual(wsl);

    // A new user turn re-binds to the now-active space.
    await transport.sendMessages({
      messages: [user, assistant, { ...user, id: "u2" }] as UIMessage[],
    });
    expect(runAgentStream.mock.calls[2][0].toolContext.env).toEqual({
      kind: "local",
    });
  });
});

describe("automatic project memory", () => {
  const local: WorkspaceEnv = { kind: "local" };

  async function send(root: string, getEnv: () => WorkspaceEnv = () => local) {
    await makeTransport(getEnv, root).sendMessages({ messages: [] });
    return lastRun().projectMemory;
  }

  it("never sends a memory symlink's protected target to the model", async () => {
    commands.fs_canonicalize.mockResolvedValue("/repo-secret/.env");
    expect(await send("/repo-secret")).toBeNull();
    expect(callsTo("fs_read_project_memory")).toHaveLength(0);
    expect(callsTo("ai_read_file")).toHaveLength(0);
  });

  it("omits memory rejected by the native project boundary", async () => {
    commands.fs_canonicalize.mockResolvedValue("/outside/instructions.md");
    commands.fs_read_project_memory.mockRejectedValue(
      new Error("outside project"),
    );
    expect(await send("/repo-escape")).toBeNull();
  });

  it("passes ordinary memory bytes and rechecks the next turn", async () => {
    commands.fs_canonicalize.mockResolvedValue("/repo-normal/TERAX.md");
    commands.fs_read_project_memory.mockResolvedValue("project instructions");
    expect(await send("/repo-normal")).toBe("project instructions");
    expect(commands.fs_read_project_memory).toHaveBeenCalledWith({
      root: "/repo-normal",
      checkedPath: "/repo-normal/TERAX.md",
      workspace: local,
    });
    commands.fs_canonicalize.mockResolvedValue("/repo-normal/.env");
    expect(await send("/repo-normal")).toBeNull();
  });

  it("fails closed if canonicalization fails", async () => {
    commands.fs_canonicalize.mockRejectedValue(new Error("unavailable"));
    expect(await send("/repo-missing")).toBeNull();
    expect(callsTo("fs_read_project_memory")).toHaveLength(0);
  });

  it("keeps the captured workspace when it changes during canonicalization", async () => {
    let active: WorkspaceEnv = local;
    commands.fs_canonicalize.mockImplementation(async () => {
      active = { kind: "wsl", distro: "Ubuntu" };
      return "/repo-switch/TERAX.md";
    });
    commands.fs_read_project_memory.mockResolvedValue("original workspace");
    expect(await send("/repo-switch", () => active)).toBe("original workspace");
    expect(commands.fs_read_project_memory).toHaveBeenLastCalledWith({
      root: "/repo-switch",
      checkedPath: "/repo-switch/TERAX.md",
      workspace: local,
    });
  });
});
