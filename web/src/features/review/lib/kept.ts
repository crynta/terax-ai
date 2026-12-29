import { fileKey, type ReviewFile } from "./files";
import type { ReviewComment } from "./comments";

const VIEWED = "terax.review.viewed";
const COMMENTS = "terax.review.comments";
const MAX_VIEWED = 2_000;

function read<T>(key: string, fallback: T): T {
  try {
    return (JSON.parse(localStorage.getItem(key) ?? "null") as T) ?? fallback;
  } catch {
    return fallback;
  }
}

function write(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* storage may be full or unavailable */
  }
}

const name = (root: string, file: ReviewFile) => `${root}\0${fileKey(file)}`;

export function readViewed() {
  return new Set(read<string[]>(VIEWED, []));
}

export const isViewed = (
  viewed: ReadonlySet<string>,
  root: string,
  file: ReviewFile,
) => viewed.has(name(root, file));

export function withViewed(
  viewed: ReadonlySet<string>,
  root: string,
  file: ReviewFile,
  on: boolean,
) {
  const next = new Set(viewed);
  // Last seen last, so the oldest ones go first.
  next.delete(name(root, file));
  if (on) next.add(name(root, file));
  const kept = new Set([...next].slice(-MAX_VIEWED));
  write(VIEWED, [...kept]);
  return kept;
}

type Kept = Record<string, ReviewComment[]>;

/** Written comments are work. They outlive the card and the app. */
export const readComments = (root: string) =>
  read<Kept>(COMMENTS, {})[root] ?? [];

export function keepComments(root: string, comments: readonly ReviewComment[]) {
  const { [root]: _, ...others } = read<Kept>(COMMENTS, {});
  write(
    COMMENTS,
    comments.length ? { ...others, [root]: [...comments] } : others,
  );
}

const SPACING = "terax.review.spacing";
/** Changes in spacing are shown unless someone turned them off. */
export const readSpacing = () => read(SPACING, true);
export const keepSpacing = (on: boolean) => write(SPACING, on);

const drafts = new Map<string, string>();
/** A half written comment, so closing its box by mistake loses nothing. */
export const draftText = {
  get: (key: string) => drafts.get(key) ?? "",
  set(key: string, text: string) {
    if (text) drafts.set(key, text);
    else drafts.delete(key);
  },
};
