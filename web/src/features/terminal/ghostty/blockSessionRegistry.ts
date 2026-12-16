import type { GhosttyBlockSession } from "./ghosttyBlockSessions";

export const blockSessions = new Map<number, GhosttyBlockSession>();
export function ghosttyBlocks(leafId: number): GhosttyBlockSession | undefined {
  return blockSessions.get(leafId);
}
export function disposeGhosttyBlocks(leafId: number): void {
  blockSessions.get(leafId)?.dispose();
  blockSessions.delete(leafId);
}

if (import.meta.hot)
  import.meta.hot.dispose(() => {
    for (const state of blockSessions.values()) state.dispose();
    blockSessions.clear();
  });
