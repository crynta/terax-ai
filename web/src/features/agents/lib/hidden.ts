import {
  type AgentNode,
  describe,
  type Sources,
  sessionKey,
  sessionOf,
} from "./agentList";

/** When each session was put away, by its provider id. */
export type Hidden = Readonly<Record<string, number | null>>;

/** Everything its provider calls it. A row nobody can name again has none. */
export function namesOf(key: string, from: Sources): string[] {
  const agent = from.agents[key];
  const terminal = from.terminals[key];
  const own = agent
    ? agent.native
      ? sessionKey(agent)
      : // It ended before it had a session, and never gets one.
        agent.phase === "failed" && key
    : terminal
      ? sessionOf(
          terminal,
          from.panes?.find(({ ptyId }) => ptyId === terminal.ptyId),
        )
      : from.found?.[key] && key;
  return own ? [own, ...(from.found?.[own]?.joined ?? [])] : [];
}

/** It works or waits, here or in one of its workers. */
export const busy = ({ key, kids }: AgentNode, from: Sources): boolean =>
  /needs|working/.test(describe(key, from)?.mark ?? "") ||
  kids.some((kid) => busy(kid, from));

function last({ key, kids }: AgentNode, from: Sources): number {
  const agent = from.agents[key];
  const item = describe(key, from);
  // Closing Terax ends a session too, and that is nothing it did.
  const own =
    agent && item?.ended ? agent.lastResult?.at : (item?.activeAt ?? 0);
  return Math.max(own ?? 0, ...kids.map((kid) => last(kid, from)));
}

/** Put away by the person, and quiet since. */
export function isHidden(node: AgentNode, from: Sources, hidden: Hidden) {
  const at = Math.max(
    0,
    ...namesOf(node.key, from).map((name) => hidden[name] ?? 0),
  );
  return !!at && !busy(node, from) && last(node, from) <= at;
}

/** What stays on the list, and what is put away. Workers follow their lead. */
export function split(
  nodes: readonly AgentNode[],
  away: (node: AgentNode) => boolean,
) {
  const hidden: AgentNode[] = [];
  const keep = (list: readonly AgentNode[]): AgentNode[] =>
    list.flatMap((node) => {
      const own = { ...node };
      const gone = away(node);
      if (gone) hidden.push(own);
      own.kids = keep(node.kids);
      return gone ? [] : own;
    });
  return { listed: keep(nodes), hidden };
}

/** The list after putting a row away, or taking it back. */
export function put(
  node: AgentNode,
  from: Sources,
  { ...hidden }: Record<string, number | null>,
  away: boolean,
): Hidden {
  for (const name of namesOf(node.key, from))
    if (away) hidden[name] = Math.max(Date.now(), last(node, from));
    else delete hidden[name];
  return hidden;
}
