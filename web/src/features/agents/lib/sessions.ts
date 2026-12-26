import {
  type AgentItem,
  type AgentNode,
  arrange,
  describe,
  type Sources,
} from "./agentList";

export type OpenSession = { key: string; item: AgentItem };

const ORDER = ["needs", "failed", "unread", "working"];
const place = (mark: string) => {
  const index = ORDER.indexOf(mark);
  return index < 0 ? ORDER.length : index;
};

/** Every session a person can go to: who needs them first, then the latest. */
export function sessionsToOpen(from: Sources): OpenSession[] {
  const all: OpenSession[] = [];
  const visit = (nodes: readonly AgentNode[]) => {
    for (const { key, kids } of nodes) {
      const item = describe(key, from);
      // A helper inside a session has no terminal of its own.
      const helper = !from.found?.[key] && key.includes("/");
      if (item && !helper && !item.ended && item.action !== "none")
        all.push({ key, item });
      visit(kids);
    }
  };
  visit(arrange(from));
  const at = ({ item }: OpenSession) => item.activeAt ?? item.startedAt;
  return all.sort(
    (a, b) =>
      Number(!!a.item.saved) - Number(!!b.item.saved) ||
      place(a.item.mark) - place(b.item.mark) ||
      at(b) - at(a),
  );
}
