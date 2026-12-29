import type { Preview_Serialize as Preview } from "@/core/settingsBindings";
import { displayAgent } from "@/features/agents";
import { agentView, type SetupAgent } from "@/features/settings/agents/state";

export type WelcomeRow = {
  agent: SetupAgent;
  text: string;
  /** Still being read, for the first time. */
  checking?: boolean;
  /** The main button changes something here. */
  open?: boolean;
  done?: boolean;
  /** Its command has to be run in a terminal. */
  command?: "install" | "update";
  retry?: boolean;
  problem?: string;
};

/** One agent in the words of the first start. The engine decides the state. */
export function welcomeRow(
  agent: SetupAgent,
  current?: Preview,
  error = "",
  applied = false,
): WelcomeRow {
  const view = agentView(current, error, agent);
  const row = { agent, text: view.text };
  if (view.state === "checking") return { ...row, checking: true };
  if (view.state === "unread") return { ...row, retry: true, problem: error };
  if (view.conflict)
    return { ...row, retry: true, problem: error || view.conflict };
  const open =
    !!current?.revision && !!current.status?.canApply && !!current.files.length;
  switch (view.state) {
    case "notInstalled":
      return { ...row, command: "install" };
    case "tooOld":
      return { ...row, text: "Needs a newer version", command: "update" };
    case "notSignedIn":
      return row;
    case "unavailable":
      return { ...row, retry: true };
    case "needsSession":
      return { ...row, open, done: !open, problem: error };
    case "setUp":
      return {
        ...row,
        text: open
          ? "Usage limits are off"
          : applied && agent === "codex"
            ? "Approve the Terax hooks when Codex asks"
            : "Set up",
        open,
        done: !open,
        problem: error,
      };
    default:
      return { ...row, open, problem: error };
  }
}

/** Names what is ready, once nothing here is left to do. */
export function welcomeTitle(rows: readonly WelcomeRow[]) {
  const ready = rows.filter((row) => row.done);
  if (
    !ready.length ||
    rows.some((row) => !row.done && row.command !== "install")
  )
    return "Set up agents";
  return `${ready.map((row) => displayAgent(row.agent)).join(" and ")} ${ready.length > 1 ? "are" : "is"} ready`;
}
