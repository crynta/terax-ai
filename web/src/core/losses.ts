import type { Loss } from "@/core/commands";

const agentName = (agent: string | null | undefined) =>
  agent ? agent[0].toUpperCase() + agent.slice(1) : "An agent";

/** One thing that quitting would end, by its real name. */
export function lossText({ kind, name, agent, folder }: Loss): string {
  const at = name ? ` on “${name}”` : folder ? ` in ${folder}` : "";
  const place = folder ? ` in ${folder}` : "";
  switch (kind) {
    case "working":
      return `${agentName(agent)} is working${at}`;
    case "waiting":
      return `${agentName(agent)} waits for your decision${at}`;
    case "session":
      return `${agentName(agent)} is open${place} and cannot be continued later`;
    case "process":
      return `${name ?? "A process"} is running${place}`;
    case "file":
      return `${name ?? "A file"} has unsaved changes`;
    case "answer":
      return "Ask Terax is still answering";
    case "unsaved":
      return "Results are not saved yet because the disk is full";
  }
}

const SHOWN = 4;

export function lossLines(losses: readonly Loss[]): string[] {
  const lines = losses.slice(0, SHOWN).map(lossText);
  const more = losses.length - lines.length;
  return more ? [...lines, `and ${more} more`] : lines;
}
