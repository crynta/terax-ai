import type {
  DiffHunk_Serialize,
  DiffLine_Serialize,
  FilePatch_Serialize,
} from "@/core/commands";
import {
  type Closed,
  type Folder,
  folderOf,
  isPicture,
  type ReviewFile,
} from "./files";
import type { ReviewComment } from "./comments";

export type Hunk = DiffHunk_Serialize;
export type Line = DiffLine_Serialize;
export type Patch = FilePatch_Serialize;

export type FileRow = {
  kind: "file";
  key: string;
  file: ReviewFile;
  closed: boolean;
  why?: Closed;
  /** Where it is inside the folder it is listed under. */
  within: string;
};
export type FolderRow = {
  kind: "folder";
  key: string;
  /** Its first file. */
  file: ReviewFile;
  folder: Folder;
  closed: boolean;
};
export type HunkRow = {
  kind: "hunk";
  key: string;
  file: ReviewFile;
  hunk: Hunk;
  /** Unchanged lines between this change and the one above. */
  above: number;
};
export type LineRow = {
  kind: "line";
  key: string;
  file: ReviewFile;
  hunk: Hunk;
  index: number;
};
export type Row =
  | FolderRow
  | FileRow
  | HunkRow
  | LineRow
  | { kind: "note"; key: string; file: ReviewFile; text: string }
  | { kind: "picture"; key: string; file: ReviewFile }
  | { kind: "waiting"; key: string; file: ReviewFile }
  | { kind: "comment"; key: string; file: ReviewFile; comment: ReviewComment }
  | { kind: "draft"; key: string; file: ReviewFile }
  | { kind: "below"; key: string; file: ReviewFile; hunk: Hunk }
  | { kind: "end"; key: string; file: ReviewFile };

const MAX_LINE = 1_000;
/** How much of a line is shown. A line of data is cut, one of code is not. */
export const shownLength = (text: string) =>
  text.length > MAX_LINE ? 400 : text.length;

/**
 * Names for the lines of a patch that hold while an agent writes elsewhere in
 * the file. The old side never moves, so an added line is named after the last
 * old line above it.
 */
export function lineKeys(path: string, hunks: readonly Hunk[]) {
  const keys: string[][] = [];
  for (const hunk of hunks) {
    let old = hunk.oldStart - 1;
    let after = 0;
    keys.push(
      hunk.lines.map((line) => {
        if (line.oldLine !== null) {
          old = line.oldLine;
          after = 0;
          return `${path}\0${old}`;
        }
        after += 1;
        return `${path}\0${old}+${after}`;
      }),
    );
  }
  return keys;
}

export const UNFOLD = 40;

/** The first line after a hunk, on both sides. */
const after = (hunk: Hunk) => ({
  old: hunk.oldStart + hunk.oldLines,
  next: hunk.newStart + hunk.newLines,
});

/** The unchanged lines to read next, above a hunk or below the last one. */
export function unfoldable(hunk: Hunk, above?: number) {
  if (above === undefined) return { first: after(hunk).next, count: UNFOLD };
  const count = above <= UNFOLD * 1.5 ? above : UNFOLD;
  return { first: hunk.newStart - count, count };
}

/** The same hunk with unchanged lines around it. */
export function unfold(
  hunk: Hunk,
  side: "above" | "below",
  texts: readonly string[],
): Hunk {
  const { length } = texts;
  const end = after(hunk);
  const [old, next] =
    side === "above"
      ? [hunk.oldStart - length, hunk.newStart - length]
      : [end.old, end.next];
  const lines = texts.map((text, at) => ({
    kind: "context" as const,
    text,
    oldLine: old + at,
    newLine: next + at,
    noNewline: false,
  }));
  return {
    ...hunk,
    oldStart: side === "above" ? old : hunk.oldStart,
    newStart: side === "above" ? next : hunk.newStart,
    oldLines: hunk.oldLines + length,
    newLines: hunk.newLines + length,
    lines:
      side === "above" ? [...lines, ...hunk.lines] : [...hunk.lines, ...lines],
  };
}

/** Git shows three lines after a change. Fewer means the file ends there. */
const maybeMore = (hunk: Hunk) =>
  hunk.lines.length > 3 &&
  hunk.lines.slice(-3).every((l) => l.kind === "context" && !l.noNewline);

export function noteFor(
  file: ReviewFile,
  patch: Patch | undefined,
  spacing = true,
) {
  if (file.submodule) return "Points to another commit of a submodule.";
  if (file.binary) return "Not a text file.";
  if (!patch || patch.hunks.length || patch.truncated) return "";
  if (file.status === "renamed") return "Renamed. The content is the same.";
  if (file.added + file.removed === 0 && file.before === file.after)
    return "Only the file mode changed.";
  if (!spacing && file.added + file.removed) return "Only spacing changed.";
  return file.status === "deleted"
    ? "This empty file is gone."
    : "An empty file.";
}

export type Draft = {
  path: string;
  side: "old" | "new";
  start: number;
  end: number;
};

type Options = {
  folders: readonly Folder[];
  folded(folder: Folder): boolean;
  /** Changes in spacing are shown too. */
  spacing: boolean;
  /** Nothing follows the last change of this file. */
  ended?(file: ReviewFile): boolean;
  closed(file: ReviewFile): { closed: boolean; why?: Closed };
  patch(file: ReviewFile): Patch | undefined;
  comments: readonly ReviewComment[];
  draft?: Draft;
};

const sameLine = (line: Line, side: "old" | "new", at: number) =>
  side === "old"
    ? line.kind === "remove" && line.oldLine === at
    : line.kind !== "remove" && line.newLine === at;

export function buildRows(options: Options): Row[] {
  const rows: Row[] = [];
  const { draft } = options;
  const files = options.folders.flatMap((folder) => {
    const closed = options.folded(folder);
    return folder.files.map((file, at) => ({ file, at, folder, closed }));
  });
  for (const { file, at, folder, closed: folded } of files) {
    const { path } = file;
    if (at === 0)
      rows.push({
        kind: "folder",
        key: `d\0${folder.path}`,
        file,
        folder,
        closed: folded,
      });
    if (folded) continue;
    const { closed, why } = options.closed(file);
    const within = folderOf(path).slice(
      folder.path ? folder.path.length + 1 : 0,
    );
    rows.push({ kind: "file", key: `f\0${path}`, file, closed, why, within });
    if (closed) continue;
    const patch = options.patch(file);
    const comments = options.comments.filter((c) => c.path === path);
    const placed = new Set<ReviewComment>();
    if (isPicture(file)) {
      rows.push({ kind: "picture", key: `p\0${path}`, file });
    } else if (!patch && !file.binary && !file.submodule) {
      rows.push({ kind: "waiting", key: `w\0${path}`, file });
    }
    const note = noteFor(file, patch, options.spacing);
    if (note && !isPicture(file))
      rows.push({ kind: "note", key: `n\0${path}`, file, text: note });
    if (patch) {
      const keys = lineKeys(path, patch.hunks);
      let next = 1;
      for (const [at, hunk] of patch.hunks.entries()) {
        rows.push({
          kind: "hunk",
          key: `h\0${path}\0${at}`,
          file,
          hunk,
          above: Math.max(0, hunk.newStart - next),
        });
        next = after(hunk).next;
        for (const [index, line] of hunk.lines.entries()) {
          rows.push({ kind: "line", key: keys[at][index], file, hunk, index });
          for (const comment of comments)
            if (
              !placed.has(comment) &&
              sameLine(line, comment.side, comment.end)
            ) {
              placed.add(comment);
              rows.push({
                kind: "comment",
                key: `c\0${comment.id}`,
                file,
                comment,
              });
            }
          if (draft?.path === path && sameLine(line, draft.side, draft.end))
            rows.push({ kind: "draft", key: "draft", file });
        }
      }
      if (patch.truncated)
        rows.push({
          kind: "note",
          key: `t\0${path}`,
          file,
          text: "The rest is too long to show here.",
        });
      const last = patch.hunks.at(-1);
      if (last && !patch.truncated && !options.ended?.(file) && maybeMore(last))
        rows.push({ kind: "below", key: `b\0${path}`, file, hunk: last });
    }
    for (const comment of comments)
      if (!placed.has(comment))
        rows.push({ kind: "comment", key: `c\0${comment.id}`, file, comment });
    rows.push({ kind: "end", key: `e\0${path}`, file });
  }
  return rows;
}

/** The function a hunk is in, where Git knows it. */
export const hunkPlace = (hunk: Hunk) =>
  /^@@ [^@]* @@ ?(.*)$/.exec(hunk.header)?.[1].trim() ?? "";

/** How far a line is set in, so its wrapped part starts there too. */
export function indent(text: string) {
  let width = 0;
  for (const char of text) {
    if (char === "\t") width += 2;
    else if (char === " ") width += 1;
    else break;
  }
  return Math.min(width, 24);
}

/** The first line a hunk changes, as an editor counts it. */
export function firstChange(hunk: Hunk) {
  let last = hunk.newStart;
  for (const line of hunk.lines) {
    if (line.kind === "add") return line.newLine ?? last;
    if (line.kind === "remove") return Math.max(1, last);
    last = (line.newLine ?? last) + 1;
  }
  return Math.max(1, hunk.newStart);
}

/** The part of a line that differs from the line it replaced. */
export type Span = readonly [start: number, end: number];

export function changedParts(hunk: Hunk): (Span | undefined)[] {
  const parts: (Span | undefined)[] = new Array(hunk.lines.length);
  const { lines } = hunk;
  for (let at = 0; at < lines.length; ) {
    let removed = at;
    while (lines[removed]?.kind === "remove") removed += 1;
    let added = removed;
    while (lines[added]?.kind === "add") added += 1;
    const pairs = removed - at;
    if (pairs && pairs === added - removed) {
      for (let pair = 0; pair < pairs; pair += 1) {
        const old = lines[at + pair].text;
        const next = lines[removed + pair].text;
        if (old.length > MAX_LINE || next.length > MAX_LINE) continue;
        const most = Math.min(old.length, next.length);
        let start = 0;
        while (start < most && old[start] === next[start]) start += 1;
        let end = 0;
        while (
          end < most - start &&
          old[old.length - 1 - end] === next[next.length - 1 - end]
        )
          end += 1;
        // Two lines with little in common are easier to read unmarked.
        if ((start + end) * 3 < most) continue;
        if (old.length - end > start)
          parts[at + pair] = [start, old.length - end];
        if (next.length - end > start)
          parts[removed + pair] = [start, next.length - end];
      }
    }
    at = Math.max(added, at + 1);
  }
  return parts;
}
