import { type Agent, waitsOnUser } from "@/modules/agents/model";

/** Consecutive one-second ticks of changing output that mean an agent works. */
export const ACTIVE_TICKS = 3;
/** Consecutive ticks without output after which a working agent has stopped. */
export const QUIET_TICKS = 4;
/** A starting agent draws its banner; that is not work. */
export const STARTUP_GRACE_MS = 6000;

export type ActivityTrack = {
  revision: number | null;
  active: number;
  quiet: number;
};

export const NEW_TRACK: ActivityTrack = { revision: null, active: 0, quiet: 0 };

/**
 * One tick of watching an agent that reports no state of its own. Output that
 * keeps changing means it works, a still screen means it stopped. A tick in
 * which the user typed counts for neither: the echo is output too.
 */
export function stepActivity(
  track: ActivityTrack,
  revision: number | null,
  typed: boolean,
): { track: ActivityTrack; verdict: "working" | "quiet" | null } {
  if (revision === null || track.revision === null || typed) {
    return { track: { ...track, revision }, verdict: null };
  }
  if (revision !== track.revision) {
    const active = track.active + 1;
    return {
      track: { revision, active, quiet: 0 },
      verdict: active >= ACTIVE_TICKS ? "working" : null,
    };
  }
  const quiet = track.quiet + 1;
  return {
    track: { revision, active: 0, quiet },
    verdict: quiet >= QUIET_TICKS ? "quiet" : null,
  };
}

/** Rows at the bottom of the screen that hold an agent's question or approval box. */
export const PROMPT_ROWS = 6;

/**
 * How a hooked agent's screen is read for an answer given at its own prompt:
 * `screen` watches the whole terminal; `prompt` only its bottom rows, used while
 * a sub-agent runs, whose progress lines change the screen above the waiting
 * question without any answer. Null when it is not watched.
 */
export function answerWatch(
  agent: Pick<Agent, "provenance" | "state" | "waitingReason" | "subagents">,
): "screen" | "prompt" | null {
  if (agent.provenance !== "hook" || !waitsOnUser(agent)) return null;
  const busy = Object.values(agent.subagents).some(
    (sub) => sub.state === "running",
  );
  return busy ? "prompt" : "screen";
}

/**
 * A number standing for the last `PROMPT_ROWS` non-blank lines of `text`: it
 * stays the same while a question box sits still, and moves with the spinner
 * that replaces it once the agent works again.
 */
export function promptRevision(text: string): number {
  const lines = text.split("\n").map((line) => line.trimEnd());
  while (lines.length && !lines[lines.length - 1]) lines.pop();
  const tail = lines.slice(-PROMPT_ROWS).join("\n");
  let hash = 5381;
  for (let i = 0; i < tail.length; i += 1) {
    hash = ((hash * 33) ^ tail.charCodeAt(i)) >>> 0;
  }
  return hash;
}
