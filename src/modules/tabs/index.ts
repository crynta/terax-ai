export { TabBar, TabIcon } from "./TabBar";
export { TabSwitcherHud } from "./TabSwitcherHud";
export {
  useTabSwitcher,
  type TabSwitcherState,
} from "./lib/useTabSwitcher";
export { dynamicTitleOf, labelFor, tooltipFor } from "./lib/tabLabel";
export {
  MAX_PANES_PER_TAB,
  useTabs,
  nextActiveInSpace,
  canReplaceLastTab,
  planCloseTabsToRight,
  planCloseOtherTabs,
  type CloseTabsPlan,
  type Tab,
  type EditorTab,
  type DocView,
  type PreviewTab,
  type MarkdownTab,
  type AiDiffTab,
  type GitDiffTab,
  type GitHistoryTab,
  type GitCommitFileDiffTab,
  type SettingsPageTab,
  type AiDiffStatus,
} from "./lib/useTabs";
export {
  droppedScratchIds,
  hasUnsavedEditorContent,
  isUntitledTab,
  scratchIdsOf,
  type UntitledActions,
} from "./lib/untitledTabs";
export { useWorkspaceCwd } from "./lib/useWorkspaceCwd";
export { useWindowTitle } from "./lib/useWindowTitle";
