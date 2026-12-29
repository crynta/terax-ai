import type {
  FolderTurns_Serialize,
  GaveUp,
  ReviewPage_Serialize,
  PageProblem,
  PageScope,
  TurnView_Serialize,
  UndoRefusal,
} from "@/core/commands";

export type Turn = TurnView_Serialize;

export const who = ({ agent, name }: Pick<Turn, "agent" | "name">) =>
  name?.trim() ||
  (agent ? agent[0].toUpperCase() + agent.slice(1) : "An agent");

const list = new Intl.ListFormat("en", { type: "conjunction" });

export function clock(at: number, now = Date.now()) {
  const date = new Date(at);
  const time = date.toLocaleTimeString([], {
    hour: "numeric",
    minute: "2-digit",
  });
  if (date.toDateString() === new Date(now).toDateString()) return time;
  return `${date.toLocaleDateString([], { day: "numeric", month: "short" })}, ${time}`;
}

export function ago(at: number, now = Date.now()) {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours} h ago` : `on ${clock(at, now)}`;
}

/** The turn to show when no other was picked: the running one, or the last. */
export const latestTurn = (turns: readonly Turn[]) =>
  turns.filter((turn) => turn.running).at(-1) ?? turns.at(-1);

export function turnSentence(turn: Turn) {
  const name = who(turn);
  const others = turn.others.length
    ? ` ${list.format(turn.others)} ${turn.others.length > 1 ? "were" : "was"} active here too, so some of this may be theirs.`
    : "";
  if (turn.running)
    return `Changed since ${clock(turn.startedAt)}, while ${name} works.${others}`;
  if (turn.openEnded || !turn.endedAt)
    return `Changed since ${clock(turn.startedAt)}, when ${name} started. Terax did not see this turn end, so later changes are in here too.`;
  const [start, end] = [clock(turn.startedAt), clock(turn.endedAt)];
  return start === end
    ? `Changed at ${start}, while ${name} worked.${others}`
    : `Changed between ${start} and ${end}, while ${name} worked.${others}`;
}

export function scopeSentence(
  scope: PageScope,
  page: ReviewPage_Serialize | undefined,
  turn: Turn | undefined,
) {
  if (scope.kind === "turn") return turn ? turnSentence(turn) : "";
  if (scope.kind === "uncommitted") return "Everything since the last commit.";
  if (scope.kind === "branch")
    return page?.base ? `Everything since ${page.base}.` : "";
  if (!page) return "";
  if (page.since)
    return `Everything since the first turn here, ${ago(page.since)}.`;
  if (!page.reviewedAt) return "Everything since the last commit.";
  return `Since you marked everything reviewed, ${ago(page.reviewedAt)}${
    page.reviewedOn ? `, on ${page.reviewedOn}` : ""
  }.`;
}

export const gaveUp: Record<GaveUp, string> = {
  tooManyFiles:
    "More than 5,000 files changed here. That is too many to keep. Is a build folder missing from .gitignore?",
  tooLarge:
    "The changes here are too large to keep. Is a build folder missing from .gitignore?",
  slow: "This folder takes too long to read.",
};

export function problemText(problem: PageProblem): {
  title: string;
  text: string;
  retry?: boolean;
} {
  switch (problem.kind) {
    case "notGit":
      return {
        title: "This folder is not in Git",
        text: "Terax compares files with Git, so there is nothing to follow or review here.",
      };
    case "wsl":
      return {
        title: "Not for WSL folders yet",
        text: "Terax cannot keep turns or compare changes inside WSL. The Git panel works there.",
      };
    case "noGit":
      return { title: "Git is needed", text: problem.message, retry: true };
    case "gaveUp":
      return {
        title: "Too much to show",
        text: gaveUp[problem.reason],
        retry: true,
      };
    case "gone":
      return {
        title: "This turn is no longer kept",
        text: "Terax keeps the last 30 turns of a folder, for up to two weeks.",
      };
    case "noBase":
      return {
        title: "Nothing to compare with",
        text: "This is the main branch and it has no copy on a remote.",
      };
    case "failed":
      return {
        title: "The changes could not be read",
        text: problem.message,
        retry: true,
      };
  }
}

export function emptyText(
  scope: PageScope,
  page: ReviewPage_Serialize,
  turns: number,
): { title: string; text?: string } {
  if (scope.kind === "new" && page.reviewedAt)
    return { title: "Nothing new to review" };
  if (scope.kind === "turn" && !turns)
    return {
      title: "No turns yet",
      text: "Each turn of Claude or Codex in this folder shows up here.",
    };
  if (scope.kind === "turn")
    return {
      title: page.live ? "No changes yet" : "This turn changed no files",
    };
  if (scope.kind === "branch")
    return { title: `The same as ${page.base ?? "its base"}` };
  return {
    title: scope.kind === "new" && page.since ? "No changes" : "All committed",
  };
}

const files = (paths: readonly string[]) =>
  paths.length > 3
    ? `${paths.slice(0, 2).join(", ")} and ${paths.length - 2} more`
    : list.format(paths);

export function refusalText(refusal: UndoRefusal) {
  switch (refusal.kind) {
    case "changed":
      return `Changed since you looked: ${files(refusal.paths)}. Nothing was undone.`;
    case "staged":
      return `Part of ${files(refusal.paths)} is staged and would be lost. Commit or unstage it first.`;
    case "conflict":
      return `${files(refusal.paths)} has a merge conflict. Resolve it first.`;
    case "agentsWorking":
      return `${list.format(refusal.names)} ${refusal.names.length > 1 ? "work" : "works"} here right now. Wait or stop ${refusal.names.length > 1 ? "them" : "it"} first.`;
    case "gone":
      return "This is no longer kept.";
    case "wholeFileOnly":
      return "This change can only be undone with the whole file.";
    case "unsupported":
      return "This file cannot be undone here.";
    case "gaveUp":
      return gaveUp[refusal.reason];
  }
}

const skipped: Record<string, string> = {
  "ignored-file-in-the-way": "an ignored file is in its place",
  submodule: "submodules are left alone",
  "not-saved": "it was too large to keep",
};
export const skippedText = (reason: string) =>
  skipped[reason] ?? "it could not be written";

/** Marks that could not be kept are said out loud, once, in the card. */
export const marksNote = (folder: FolderTurns_Serialize | undefined) =>
  folder?.gaveUp ? `The last turn was not kept. ${gaveUp[folder.gaveUp]}` : "";
