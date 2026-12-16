import type { SpaceView_Serialize } from "@/core/commands";
import { describe, expect, it, vi } from "vitest";
import { createBenchApp } from "../app";

const { workspaceCommand, workspacePane, settingsUpdate } = vi.hoisted(() => ({
  workspaceCommand: vi.fn(),
  workspacePane: vi.fn(),
  settingsUpdate: vi.fn(),
}));

vi.mock("@/core/commands", () => ({
  commands: { workspaceCommand, workspacePane, settingsUpdate },
}));
const terminal = {
  waitForBenchSession: vi.fn(),
  readBenchBuffer: vi.fn(),
  writeToGhosttySession: vi.fn(),
  readTerminalClipboard: vi.fn(),
  writeTerminalClipboard: vi.fn(),
  terminalDebugStats: vi.fn(),
};

const agent = {
  kind: "agentGroup",
  cwd: "/bench",
  title: "agent",
  instances: 1,
} as const;

describe("app-lab workspace actions", () => {
  it("reads the current tab view after asynchronous workspace actions", async () => {
    let space: SpaceView_Serialize = { tabs: [], activeTabId: 1, tabMru: [1] };
    const app = createBenchApp(
      {
        space: () => space,
        spaceId: () => "bench-space",
        renderer: () => "auto",
      },
      terminal,
    );
    workspaceCommand.mockResolvedValueOnce(2);
    await expect(app.openTab(agent)).resolves.toBe(2);
    expect(workspaceCommand).toHaveBeenLastCalledWith({
      kind: "openTab",
      spaceId: "bench-space",
      tab: agent,
      activate: true,
    });
    expect(app.activeId).toBe(1);
    space = { ...space, activeTabId: 2 };
    expect(app.activeId).toBe(2);
    await app.setActiveId(1);
    expect(workspaceCommand).toHaveBeenLastCalledWith({
      kind: "focusTab",
      tabId: 1,
    });

    workspacePane.mockResolvedValueOnce(3);
    await expect(app.splitActivePane(2, "col")).resolves.toBe(3);
    expect(workspacePane).toHaveBeenLastCalledWith(2, {
      kind: "split",
      direction: "col",
    });

    await app.setWindowVibrancy(true);
    expect(settingsUpdate).toHaveBeenLastCalledWith(
      { windowVibrancy: true },
      null,
    );
  });

  it("rejects missing workspace and refused tab creation", async () => {
    let spaceId: string | undefined;
    const app = createBenchApp(
      {
        space: () => undefined,
        spaceId: () => spaceId,
        renderer: () => "auto",
      },
      terminal,
    );
    await expect(app.openTab(agent)).rejects.toThrow(
      "No active benchmark workspace",
    );
    spaceId = "bench-space";
    workspaceCommand.mockResolvedValueOnce(null);
    await expect(app.openTab(agent)).rejects.toThrow("refused to open");
  });
});
