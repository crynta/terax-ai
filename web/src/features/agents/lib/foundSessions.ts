import {
  commands,
  type FoundSessions_Serialize,
  type FoundSession_Serialize,
} from "@/core/commands";

// Live updates are keyed by session so one timestamp costs one row.
// The private export and older snapshots carry the same rows as an array.
export type FoundTopic = Omit<FoundSessions_Serialize, "sessions"> & {
  sessions?: FoundSession_Serialize[];
  [key: `row:${string}`]: FoundSession_Serialize;
};
export function foundRows(value?: FoundTopic): FoundSession_Serialize[] {
  if (!value) return [];
  return (
    value.sessions ??
    Object.keys(value)
      .filter((key): key is `row:${string}` => key.startsWith("row:"))
      .map((key) => value[key])
  );
}

export type {
  FoundProject_Serialize as FoundProject,
  FoundPane_Serialize as FoundPane,
  FoundSession_Serialize as FoundSession,
  FoundSessions_Serialize as FoundSessions,
} from "@/core/commands";

let watchers = 0;

export const foundSessions = {
  /** Several views can look at once, and the engine only knows on and off. */
  async watch(on: boolean) {
    watchers += on ? 1 : -1;
    if (watchers === (on ? 1 : 0)) await commands.agentSessionsWatch(on);
  },
  search: commands.agentSessionsSearch,
  moreFor: commands.agentSessionsMoreFor,
  open: commands.agentSessionOpen,
};
