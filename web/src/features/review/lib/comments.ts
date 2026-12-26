import type { Hunk } from "./rows";

export type Side = "old" | "new";

export type ReviewComment = {
  id: string;
  path: string;
  side: Side;
  start: number;
  end: number;
  /** The code as it was when the comment was written. */
  quote: string[];
  text: string;
  /** Its lines are no longer in the changes, or no longer in one place only. */
  stale?: boolean;
};

const MAX_QUOTE = 40;

/** The lines of one side that a diff shows, in order. */
function sideLines(hunks: readonly Hunk[], side: Side) {
  const lines: { at: number; text: string }[] = [];
  for (const hunk of hunks)
    for (const line of hunk.lines) {
      const at = side === "old" ? line.oldLine : line.newLine;
      if (at !== null && line.kind !== (side === "old" ? "add" : "remove"))
        lines.push({ at, text: line.text });
    }
  return lines;
}

export function quoteOf(
  hunks: readonly Hunk[],
  side: Side,
  start: number,
  end: number,
) {
  return sideLines(hunks, side)
    .filter(({ at }) => at >= start && at <= end)
    .slice(0, MAX_QUOTE)
    .map(({ text }) => text.replace(/\r$/, ""));
}

const matches = (
  lines: readonly { at: number; text: string }[],
  from: number,
  quote: readonly string[],
) =>
  quote.every((text, offset) => {
    const line = lines[from + offset];
    return (
      line?.text.replace(/\r$/, "") === text &&
      line.at === lines[from].at + offset
    );
  });

/**
 * Finds the code of a comment again after the file changed. Lines that only
 * moved keep their comment, and one that fits two places is not guessed.
 */
export function follow(
  comment: ReviewComment,
  hunks: readonly Hunk[],
): ReviewComment {
  const { quote } = comment;
  const lines = sideLines(hunks, comment.side);
  const here = lines.findIndex(({ at }) => at === comment.start);
  if (here >= 0 && matches(lines, here, quote))
    return comment.stale ? { ...comment, stale: false } : comment;
  const places = lines.flatMap((_, from) =>
    matches(lines, from, quote) ? [from] : [],
  );
  if (places.length !== 1 || !quote.some((line) => line.trim()))
    return comment.stale ? comment : { ...comment, stale: true };
  const start = lines[places[0]].at;
  return {
    ...comment,
    start,
    end: start + (comment.end - comment.start),
    stale: false,
  };
}

export const placeOf = ({ side, start, end }: Omit<ReviewComment, "id">) =>
  `${side === "old" ? "removed " : ""}${
    start === end ? `line ${start}` : `lines ${start} to ${end}`
  }`;

/** One plain message an agent, or anyone, can read. */
export function asPrompt(comments: readonly ReviewComment[]) {
  const parts = comments.map((comment) => {
    const place = `${placeOf(comment)}${comment.stale ? ", moved or gone since" : ""}`;
    const code = comment.quote.map((line) => `> ${line}`.trimEnd());
    return [`${comment.path}, ${place}`, ...code, "", comment.text.trim()].join(
      "\n",
    );
  });
  return [
    comments.length === 1
      ? "A review comment on your changes:"
      : `${comments.length} review comments on your changes:`,
    ...parts,
  ].join("\n\n");
}
