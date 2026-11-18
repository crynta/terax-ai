import type { Tab } from "@/modules/tabs";
import { ptyIdForLeaf, useAgentActivityStore } from "@/modules/terminal";
import { flashPane } from "@/modules/terminal/lib/paneFlash";
import {
  type PaneRevealRequest,
  revealTone,
  tabOfLeaf,
} from "./lib/paneReveal";

/** Shows the pane's tab (and space) and flashes the pane once it is on screen. */
export function revealPane(
  tabs: readonly Tab[],
  request: PaneRevealRequest,
  activate: (tabId: number, leafId: number) => void,
): boolean {
  const tab = tabOfLeaf(tabs, request.paneId);
  if (!tab) return false;
  activate(tab.id, request.paneId);
  const ptyId = ptyIdForLeaf(request.paneId);
  const phase =
    ptyId === null ? undefined : useAgentActivityStore.getState().phases[ptyId];
  const tone = revealTone(request.state, phase);
  requestAnimationFrame(() => flashPane(request.paneId, tone));
  return true;
}
