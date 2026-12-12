import type { PaneNode_Serialize, Tab_Serialize } from "@/core/commands";
import { drainEventLog, listenerCensus } from "./eventLog";
import { gpuCounters } from "./gpuCounters";
import type { BenchAppApi } from "./types";

/** Layout of the open tabs, so a report says which tab each sample was taken on. */
function tabSummary(tabs: readonly Tab_Serialize[], activeId: number | null) {
  return tabs.map((tab) => ({
    id: tab.id,
    kind: tab.kind,
    active: tab.id === activeId,
    cold: tab.cold,
    leaves: tab.kind === "terminal" ? countLeaves(tab.tree) : 0,
  }));
}

function countLeaves(node: PaneNode_Serialize): number {
  if (node.kind === "leaf") return 1;
  return node.children.reduce((sum, child) => sum + countLeaves(child), 0);
}

/**
 * In-app counters for one sample: the terminal diagnostics (WASM memory per instance, canvas pool,
 * GPU buffer sizes, sessions, presentation) plus DOM size. `performance.memory` does not exist in
 * WebKit, so the JS heap cannot be read from the page; the orchestrator attributes WebKit malloc
 * with footprint/vmmap instead.
 */
export function collectDiagnostics(app: BenchAppApi) {
  return {
    ...app.terminalDiagnostics(),
    dom: {
      elements: document.getElementsByTagName("*").length,
      canvases: document.querySelectorAll("canvas").length,
      canvasPixels: [...document.querySelectorAll("canvas")].reduce(
        (sum, canvas) => sum + canvas.width * canvas.height,
        0,
      ),
      attachedCanvases: [...document.querySelectorAll("canvas")].filter(
        (canvas) => canvas.isConnected,
      ).length,
    },
    tabs: tabSummary(app.tabs, app.activeId),
    counters: gpuCounters.instrumented ? { ...gpuCounters } : null,
    page: gpuCounters.instrumented ? pageCensus() : null,
    // Running CSS/Web animations keep the compositor committing frames while the window is idle.
    animations: document.getAnimations?.().length ?? null,
    devicePixelRatio: window.devicePixelRatio,
    innerSize: [window.innerWidth, window.innerHeight],
    visibility: document.visibilityState,
    hasFocus: document.hasFocus(),
  };
}

/**
 * What the page holds besides the terminals, for leak hunting: DOM nodes by kind, explorer rows,
 * listeners left on long-lived targets, resource-timing entries, and the page events since the
 * previous sample (see eventLog.ts).
 */
function pageCensus() {
  const log = drainEventLog();
  return {
    nodes: countNodes(),
    explorerRows: document.querySelectorAll("[data-fs-path]").length,
    listeners: listenerCensus(),
    resourceEntries: performance.getEntriesByType("resource").length,
    events: log.events,
    eventsDropped: log.dropped,
  };
}

function countNodes(): number {
  const walker = document.createTreeWalker(document, NodeFilter.SHOW_ALL);
  let count = 0;
  while (walker.nextNode()) count++;
  return count;
}
