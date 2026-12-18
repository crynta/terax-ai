export {
  subscribeAgentSignals,
  useAgentActivityStore,
} from "./lib/agentActivity";
export {
  findLeafCwd,
  hasLeaf,
  leafIds,
  type PaneBounds,
  type PaneNode,
} from "./lib/panes";
export {
  clearFocusedTerminal,
  disposeSession,
  leafHasForegroundProcess,
  leafIdForPty,
  leafScreen,
  navigateFocusedBlocks,
  ptyIdForLeaf,
  whenSessionReady,
  writeToSession,
} from "./lib/terminalSessionApi";
export {
  onLongCommand,
  type LongCommandEvent,
} from "./lib/longCommandEvents";
export { useTerminalTitleStore } from "./lib/terminalTitles";
export { isTerminalSurfaceTarget } from "./lib/terminalSurfaceTarget";
export {
  type TerminalPathDropTarget,
  useTerminalFileDrop,
} from "./lib/useTerminalFileDrop";
export type { TerminalPaneHandle } from "./TerminalPane";
export { type PaneActions, TerminalStack } from "./TerminalStack";
export { usePaneZoomStore } from "./lib/paneZoom";
export {
  isPeeking,
  leavesLookedAt,
  peekedTab,
  usePeekStore,
} from "./lib/peek";
