import { useAgentStore } from "@/modules/agents";
import { useSpaces } from "@/modules/spaces";
import type { Tab } from "@/modules/tabs";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import { leafIdForPty, leafIds } from "@/modules/terminal";
import {
  type AgentSort,
  buildAgentRows,
  groupAgentRows,
  type ListTab,
  stepAgent,
} from "./lib/agentList";
import { useAgentMarks } from "./marksStore";
import { agentsByLeaf, useAgentRegistry } from "./registryStore";

const SORT_STORAGE_KEY = "terax.agents.sort";

export function readAgentSort(): AgentSort {
  try {
    if (window.localStorage.getItem(SORT_STORAGE_KEY) === "space") {
      return "space";
    }
  } catch {
    // storage may be unavailable
  }
  return "priority";
}

export function writeAgentSort(sort: AgentSort): void {
  try {
    window.localStorage.setItem(SORT_STORAGE_KEY, sort);
  } catch {
    // storage may be unavailable
  }
}

export function toListTabs(tabs: readonly Tab[]): ListTab[] {
  return tabs.flatMap((tab) =>
    tab.kind === "terminal"
      ? [
          {
            id: tab.id,
            spaceId: tab.spaceId,
            title: labelFor(tab),
            leaves: leafIds(tab.paneTree),
            activeLeafId: tab.activeLeafId,
          },
        ]
      : [],
  );
}

/** The agent pane `step` rows from the current one, in the order the Agents list shows. */
export function stepAgentTarget(
  tabs: readonly Tab[],
  activeId: number,
  step: 1 | -1,
): { tabId: number; leafId: number } | null {
  const { pinned, unread } = useAgentMarks.getState();
  const rows = buildAgentRows({
    agents: agentsByLeaf(useAgentRegistry.getState().registry, leafIdForPty),
    tabs: toListTabs(tabs),
    spaces: useSpaces.getState().spaces,
    activeTabId: activeId,
    local: useAgentStore.getState().localAgent,
    marks: { pinned, unread },
  });
  return stepAgent(groupAgentRows(rows, readAgentSort()), step);
}
