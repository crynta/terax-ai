import type {
  GithubChecks_Serialize,
  GithubPull_Serialize,
  GithubCheckState,
  GithubProblem,
  GithubState,
  MergeMethod,
} from "@/core/commands";

export const stateName: Record<GithubState, string> = {
  open: "Open",
  draft: "Draft",
  merged: "Merged",
  closed: "Closed",
  notPlanned: "Not planned",
};

export const checksName: Record<GithubCheckState, string> = {
  failed: "Failed",
  running: "Running",
  passed: "Passed",
  skipped: "Skipped",
};

const plural = (count: number, one: string) =>
  `${count.toLocaleString("en")} ${one}${count === 1 ? "" : "s"}`;

export function checksText({ state, list, cut }: GithubChecks_Serialize) {
  const count = (state: GithubCheckState) =>
    list.filter((check) => check.state === state).length;
  const all = list.length - count("skipped");
  const of = `of ${all}${cut ? "+" : ""} checks`;
  if (count("failed")) return `${count("failed")} ${of} failed`;
  if (state === "failed") return "Checks failed";
  if (count("running")) return `${count("running")} ${of} running`;
  if (state === "running") return "Waiting for checks";
  return count("passed")
    ? `${plural(count("passed"), "check")} passed`
    : "Checks skipped";
}

export type Tone = "good" | "wait" | "bad";

/** Whether it can be merged, or what is in the way. */
export function mergeText(
  pull: GithubPull_Serialize,
): { text: string; tone: Tone } | undefined {
  switch (pull.mergeable) {
    case "yes":
      return {
        text:
          canMerge(pull) && (pull.checks?.state ?? "passed") === "passed"
            ? "Ready to merge"
            : "No conflicts",
        tone: "good",
      };
    case "checking":
      return { text: "Checking for conflicts", tone: "wait" };
    case "conflicts":
      return { text: `Conflicts with ${pull.base}`, tone: "bad" };
    case "behind":
      return { text: `Behind ${pull.base}`, tone: "wait" };
    case "blocked":
      return { text: "Merging is blocked", tone: "wait" };
    case "queued":
      return { text: "In the merge queue", tone: "wait" };
  }
}

export const canMerge = (pull: GithubPull_Serialize) =>
  pull.mergeable === "yes" && pull.allowed && pull.methods.length > 0;

export const methodName: Record<MergeMethod, string> = {
  squash: "Squash and merge",
  merge: "Create a merge commit",
  rebase: "Rebase and merge",
};

export type Fix = "getGh" | "signIn" | "retry";

export function problemText(
  problem: GithubProblem,
  number: number,
): { title: string; text?: string; fix?: Fix } {
  switch (problem.kind) {
    case "noGh":
      return { title: "GitHub's gh is not installed", fix: "getGh" };
    case "signedOut":
      return { title: `Not signed in to ${problem.host}`, fix: "signIn" };
    case "wsl":
      return { title: "Not available in WSL folders yet" };
    case "notFound":
    case "notGithub":
      return { title: `#${number} was not found` };
    case "offline":
      return { title: "GitHub cannot be reached", fix: "retry" };
    case "failed":
      return {
        title: "This could not be read",
        text: problem.message,
        fix: "retry",
      };
    default:
      return { title: "This could not be read", fix: "retry" };
  }
}

export const asProblem = (error: unknown): GithubProblem =>
  error && typeof error === "object" && "kind" in error
    ? (error as GithubProblem)
    : { kind: "failed", message: String(error) };

const units = [
  ["year", 31_536_000],
  ["month", 2_592_000],
  ["week", 604_800],
  ["day", 86_400],
  ["hour", 3_600],
  ["minute", 60],
] as const;
const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

export function ago(at: string, now = Date.now()) {
  const seconds = (now - Date.parse(at)) / 1000;
  if (Number.isNaN(seconds)) return "";
  for (const [unit, length] of units)
    if (seconds >= length)
      return relative.format(-Math.floor(seconds / length), unit);
  return "just now";
}
