import {
  commands,
  type SpaceView_Serialize,
  type TerminalRenderer,
} from "@/core/commands";
import type { loadTerminalBench } from "@/features/terminal";
import type { Accessor } from "solid-js";
import type { BenchAppApi } from "./types";

export function createBenchApp(
  options: {
    space: Accessor<SpaceView_Serialize | undefined>;
    spaceId: Accessor<string | undefined>;
    renderer: Accessor<TerminalRenderer>;
  },
  terminal: Awaited<ReturnType<typeof loadTerminalBench>>,
): BenchAppApi {
  const {
    readBenchBuffer,
    readTerminalClipboard,
    terminalDebugStats,
    waitForBenchSession,
    writeTerminalClipboard,
    writeToGhosttySession,
  } = terminal;
  return {
    get tabs() {
      return options.space()?.tabs ?? [];
    },
    get activeId() {
      return options.space()?.activeTabId ?? null;
    },
    async setActiveId(tabId) {
      await commands.workspaceCommand({ kind: "focusTab", tabId });
    },
    async openTab(tab) {
      const spaceId = options.spaceId();
      if (!spaceId) throw new Error("No active benchmark workspace");
      const id = await commands.workspaceCommand({
        kind: "openTab",
        spaceId,
        tab,
        activate: true,
      });
      if (id === null)
        throw new Error("Workspace refused to open a benchmark tab");
      return id;
    },
    splitActivePane: (tabId, direction) =>
      commands.workspacePane(tabId, { kind: "split", direction }),
    sessionReady: waitForBenchSession,
    readBuffer: readBenchBuffer,
    write: writeToGhosttySession,
    async setWindowVibrancy(windowVibrancy) {
      await commands.settingsUpdate({ windowVibrancy }, null);
    },
    readClipboard: readTerminalClipboard,
    writeClipboard: writeTerminalClipboard,
    terminalDiagnostics: () => terminalDebugStats(options.renderer()),
  };
}
