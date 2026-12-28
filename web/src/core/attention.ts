import type { AttentionGroup, AttentionLine_Serialize } from "@/core/commands";
import { createSignal } from "solid-js";

type Marks = Readonly<Record<number, AttentionGroup>>;

const [marks, setMarks] = createSignal<Marks>(
  {},
  { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
);

/** What For you says about a tab: somebody waits, or something is new. */
export const tabMark = (tabId: number): AttentionGroup | undefined =>
  marks()[tabId];

export function markTabs(lines: readonly AttentionLine_Serialize[]) {
  const next: Record<number, AttentionGroup> = {};
  for (const { tabId, group } of lines)
    if (tabId !== null && next[tabId] !== "needs") next[tabId] = group;
  setMarks(next);
}
