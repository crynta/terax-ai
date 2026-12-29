import type { PaneNode, Tab } from "./commands";

function leafCwd(node: PaneNode, leafId: number): string | null | undefined {
  if (node.kind === "leaf") return node.id === leafId ? node.cwd : undefined;
  for (const child of node.children) {
    const cwd = leafCwd(child, leafId);
    if (cwd != null) return cwd;
  }
}

export function activeTerminalCwd(tab: Tab | null | undefined): string | null {
  return tab?.kind === "terminal"
    ? ((tab.tree && leafCwd(tab.tree, tab.activeLeafId)) ?? tab.cwd ?? null)
    : null;
}
