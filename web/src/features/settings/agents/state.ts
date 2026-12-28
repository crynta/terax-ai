import type { Preview, SetupState } from "@/core/settingsBindings";

export type SetupAgent = "claude" | "codex";

/** What the row says for each state the engine reports. */
const STATES: Record<
  SetupState,
  { text: string; action?: string; tone?: "good" | "attention" }
> = {
  notInstalled: { text: "Not installed", action: "Install" },
  tooOld: {
    text: "Too old to set up",
    action: "Update",
    tone: "attention",
  },
  notSignedIn: {
    text: "Not signed in",
    action: "Sign in",
    tone: "attention",
  },
  ready: { text: "Ready to set up", action: "Set up" },
  needsUpdate: {
    text: "Setup needs an update",
    action: "Review",
    tone: "attention",
  },
  changed: {
    text: "Changed since you set it up",
    action: "Review",
    tone: "attention",
  },
  setUp: { text: "Setup saved", tone: "good" },
  needsSession: {
    text: "Open sessions need a restart",
    tone: "attention",
  },
  unavailable: {
    text: "Version unavailable",
    action: "Try again",
    tone: "attention",
  },
};

export type AgentView = {
  state: SetupState | "checking" | "unread";
  text: string;
  conflict?: string;
  action?: string;
  tone?: "good" | "attention";
};

/** How to restart a session. Only this file says it. */
export const restartText = (agent: SetupAgent) =>
  agent === "claude"
    ? "Let each session finish. Choose Exit instead of Background in Claude Code, then resume in the same folder."
    : "Let each session finish and exit Codex. Then resume in the same folder.";

/** A session without a pane lives in Claude's background service. */
export const BACKGROUND_RESTART =
  "Runs in the background. Let it finish, then stop it and resume it in a Terax tab in the same folder.";

const needRestart = (count: number) =>
  count === 1
    ? "One open session needs a restart"
    : `${count} open sessions need a restart`;

/** Turns the engine's status into the words of the row and the bell menu. */
export function agentView(
  current?: Preview,
  error = "",
  agent?: SetupAgent,
): AgentView {
  const status = current?.status;
  if (!status)
    return error
      ? {
          state: "unread",
          text: "Its settings could not be read",
          action: "Try again",
          tone: "attention",
        }
      : { state: "checking", text: "Checking" };
  if (status.state === "changed" && !status.canApply)
    return {
      state: "changed",
      text: "Setup conflict",
      conflict: [status.reason, status.action].filter(Boolean).join(" "),
      tone: "attention",
      action: "Try again",
    };
  const view: AgentView = { state: status.state, ...STATES[status.state] };
  if (status.state === "setUp" && agent === "claude")
    view.text = current.coordination
      ? "Ready. Alerts on, works with other agents"
      : "Ready. Alerts on";
  if (status.state === "needsSession" && status.sessions.length)
    view.text = needRestart(status.sessions.length);
  return view;
}
