import type { GithubRepo } from "@/core/commands";
import { addressOf, numbersIn } from "@/features/github/lib/links";

type TerminalLinkKind = "osc8" | "url" | "path";

export type PathTarget = { path: string; line?: number; column?: number };

export type TerminalTextLink = {
  alternatives?: (PathTarget & { end: number })[];
  /** UTF-16 offsets into the scanned text, end exclusive. */
  start: number;
  end: number;
  /** The destination for URLs, the matched text for paths. */
  uri: string;
  kind: "url" | "path";
  path?: string;
  line?: number;
  column?: number;
};

/** A run of cells on one viewport row, end exclusive. */
export type TerminalLinkSegment = {
  readonly row: number;
  readonly start: number;
  readonly end: number;
};

export type TerminalLinkHit = {
  readonly kind: TerminalLinkKind;
  readonly uri: string;
  /** Text shown in the cells, bounded; empty when it could not be read. */
  readonly text: string;
  readonly segments: readonly TerminalLinkSegment[];
  readonly path?: string;
  readonly alternatives?: readonly PathTarget[];
  readonly line?: number;
  readonly column?: number;
};

/** Pure text scanner; reference patterns can plug in as further matchers. */
export type LinkMatcher = (text: string) => TerminalTextLink[];

const MAX_LINKS = 256;
const MAX_PATH_LENGTH = 1024;
const MAX_LINE_NUMBER = 9_999_999;

function urlLinkMatcher(text: string): TerminalTextLink[] {
  const links: TerminalTextLink[] = [];
  const pattern =
    /(?:https?:\/\/|mailto:|file:\/\/)[^\s<>"'`\u0000-\u001f\u007f]+/giu;
  for (
    let match = pattern.exec(text);
    match && links.length < MAX_LINKS;
    match = pattern.exec(text)
  ) {
    let uri = match[0].replace(/[.,;:!?]+$/, "");
    const balance = [0, 0, 0];
    const opens = "([{",
      closes = ")]}";
    for (let index = 0; index < uri.length; index++) {
      const open = opens.indexOf(uri[index]);
      const close = closes.indexOf(uri[index]);
      if (open >= 0) balance[open]++;
      if (close >= 0) balance[close]--;
    }
    let end = uri.length;
    while (end > 0) {
      const close = closes.indexOf(uri[end - 1]);
      if (close < 0 || balance[close] >= 0) break;
      balance[close]++;
      end--;
    }
    uri = uri.slice(0, end);
    try {
      const parsed = new URL(uri);
      const hostless =
        parsed.protocol === "mailto:" || parsed.protocol === "file:";
      if (!hostless && !parsed.hostname) continue;
      if (parsed.protocol === "file:" && parsed.pathname.length <= 1) continue;
      links.push({
        start: match.index,
        end: match.index + uri.length,
        uri,
        kind: "url",
      });
    } catch {
      /* Incomplete URLs stay ordinary terminal text. */
    }
  }
  return links;
}

const TLD_LIKE_EXTENSIONS = new Set([
  "ai",
  "app",
  "co",
  "com",
  "dev",
  "edu",
  "gov",
  "internal",
  "io",
  "lan",
  "local",
  "me",
  "net",
  "org",
  "test",
  "uk",
  "us",
]);

function pathLinkMatcher(text: string): TerminalTextLink[] {
  const links: TerminalTextLink[] = [];
  const length = text.length;
  let index = 0;
  while (index < length && links.length < MAX_LINKS) {
    while (index < length && isPathDelimiter(text.charCodeAt(index))) index++;
    const tokenStart = index;
    const quote = text[index - 1];
    if (quote === '"' || quote === "'" || quote === "`") {
      const body = text.slice(index, index + MAX_PATH_LENGTH + 1);
      const close = body.indexOf(quote);
      if (close > 0 && !/[\u0000-\u001f\u007f]/.test(body.slice(0, close))) {
        const link = pathLinkFromToken(text, index, index + close, true);
        if (link) {
          links.push(link);
          index = Math.max(link.end, index + close + 1);
          continue;
        }
      }
    }
    while (index < length && !isPathDelimiter(text.charCodeAt(index))) index++;
    if (index === tokenStart) continue;
    if (index - tokenStart > MAX_PATH_LENGTH) continue;
    const plain = pathLinkFromToken(text, tokenStart, index);
    const link =
      plain?.line === undefined
        ? (extendedPath(text, tokenStart, index) ?? plain)
        : plain;
    if (link) {
      links.push(link);
      if (link.end > index) index = link.end;
    }
  }
  return links;
}

function pathLinkFromToken(
  text: string,
  start: number,
  tokenEnd: number,
  quoted = false,
): TerminalTextLink | null {
  let end = tokenEnd;
  while (end > start && /[.,;:!?]/.test(text[end - 1])) end--;
  if (end <= start) return null;
  const token = text.slice(start, end);
  if (token.includes("://")) return null;

  let path = token;
  let line: number | undefined;
  let column: number | undefined;
  const colon = /:(\d{1,7})(?::(\d{1,7}))?(?:-\d{1,7})?$/.exec(token);
  if (colon && colon.index > 0) {
    path = token.slice(0, colon.index);
    line = Number(colon[1]);
    column = colon[2] === undefined ? undefined : Number(colon[2]);
  }

  let linkEnd = end;
  if (line === undefined && end === tokenEnd) {
    const suffix = locationSuffix(text, end);
    if (suffix) {
      line = suffix.line;
      column = suffix.column;
      linkEnd = end + suffix.length;
    }
  }
  if (line !== undefined && (line > MAX_LINE_NUMBER || line < 0)) return null;
  const explicit =
    quoted &&
    !/^[\\/]{2}/.test(path) &&
    (/[\\/]/.test(path) || (path.includes(" ") && hasExtension(path)));
  if (!explicit && !isPathShape(path, line !== undefined)) return null;
  return {
    start,
    end: linkEnd,
    uri: text.slice(start, linkEnd),
    kind: "path",
    path,
    line,
    column,
  };
}

/** `(10,5)` after a path, or Python's `", line 10`. */
function locationSuffix(
  text: string,
  from: number,
): { line: number; column?: number; length: number } | null {
  const rest = text.slice(from, from + 40);
  const paren = /^\((\d{1,7})(?:,\s?(\d{1,7}))?\)/.exec(rest);
  if (paren) {
    return {
      line: Number(paren[1]),
      column: paren[2] === undefined ? undefined : Number(paren[2]),
      length: paren[0].length,
    };
  }
  const python = /^["']?, line (\d{1,7})/.exec(rest);
  if (python) return { line: Number(python[1]), length: python[0].length };
  return null;
}

function isPathShape(path: string, hasLocation: boolean): boolean {
  if (path.length < 2 || path.length > MAX_PATH_LENGTH) return false;
  if (/^[A-Za-z]:[\\/]./.test(path)) return true;
  if (/^~[\\/]./.test(path)) return true;
  if (/^\.{1,2}[\\/]./.test(path)) return true;
  if (path.startsWith("/")) return !path.startsWith("//");
  if (/^[-+]/.test(path)) return false;
  const separated = /[\\/]/.test(path);
  if (separated) {
    if (/^[\d./\\-]+$/.test(path)) return false;
    return hasExtension(path);
  }
  if (!hasLocation) return false;
  const extension = /\.([A-Za-z][A-Za-z0-9]{0,11})$/.exec(path);
  if (!extension || !/^[\w@+-][\w@.+-]*$/.test(path)) return false;
  return !TLD_LIKE_EXTENSIONS.has(extension[1].toLowerCase());
}

function hasExtension(path: string): boolean {
  return /\.[A-Za-z][A-Za-z0-9_-]{0,15}$/.test(path);
}

function isPathDelimiter(code: number): boolean {
  if (code <= 0x20 || code === 0x7f) return true;
  switch (code) {
    case 0x22: // "
    case 0x27: // '
    case 0x60: // `
    case 0x28: // (
    case 0x29: // )
    case 0x5b: // [
    case 0x5d: // ]
    case 0x7b: // {
    case 0x7d: // }
    case 0x3c: // <
    case 0x3e: // >
    case 0x7c: // |
    case 0x3b: // ;
    case 0x2c: // ,
    case 0x2a: // *
    case 0x3f: // ?
    case 0x3d: // =
      return true;
    default:
      return false;
  }
}

const DEFAULT_LINK_MATCHERS: readonly LinkMatcher[] = [
  urlLinkMatcher,
  pathLinkMatcher,
];

/** `#123` too, where the folder has a repository on GitHub. */
export const linkMatchers = (repo?: GithubRepo): readonly LinkMatcher[] =>
  repo
    ? [
        ...DEFAULT_LINK_MATCHERS,
        (text) =>
          numbersIn(text).map(({ start, end, number }) => ({
            start,
            end,
            uri: addressOf({ repo, number }),
            kind: "url",
          })),
      ]
    : DEFAULT_LINK_MATCHERS;

/** Earlier matchers win an overlap, then the longer span. */
export function detectTerminalLinks(
  text: string,
  matchers: readonly LinkMatcher[] = DEFAULT_LINK_MATCHERS,
): TerminalTextLink[] {
  const candidates: { link: TerminalTextLink; rank: number }[] = [];
  matchers.forEach((matcher, rank) => {
    for (const link of matcher(text)) candidates.push({ link, rank });
  });
  if (candidates.length === 0) return [];
  candidates.sort(
    (a, b) =>
      a.rank - b.rank || a.link.start - b.link.start || b.link.end - a.link.end,
  );
  const accepted: TerminalTextLink[] = [];
  for (const { link } of candidates) {
    if (accepted.length >= MAX_LINKS) break;
    if (accepted.some((a) => link.start < a.end && a.start < link.end)) {
      continue;
    }
    accepted.push(link);
  }
  return accepted.sort((a, b) => a.start - b.start);
}

/** Row segments for the inclusive cell indices `first..last` of a cols-wide grid. */
export function cellSpanSegments(
  first: number,
  last: number,
  cols: number,
  rowBase: number,
): TerminalLinkSegment[] {
  const segments: TerminalLinkSegment[] = [];
  if (cols <= 0 || last < first) return segments;
  for (
    let row = Math.floor(first / cols);
    row <= Math.floor(last / cols);
    row++
  ) {
    const start = Math.max(first, row * cols) - row * cols;
    const end = Math.min(last, row * cols + cols - 1) - row * cols + 1;
    segments.push({ row: rowBase + row, start, end });
  }
  return segments;
}

/** First index whose value is >= target in a non-decreasing array. */
export function lowerBound(values: readonly number[], target: number): number {
  let low = 0;
  let high = values.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (values[mid] < target) low = mid + 1;
    else high = mid;
  }
  return low;
}

/** First index whose value is > target in a non-decreasing array. */
export function upperBound(values: readonly number[], target: number): number {
  let low = 0;
  let high = values.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (values[mid] <= target) low = mid + 1;
    else high = mid;
  }
  return low;
}

// Hover stays synchronous. Only a click resolves ambiguous word boundaries.
function extendedPath(
  text: string,
  start: number,
  tokenEnd: number,
): TerminalTextLink | null {
  const quote = text[start - 1];
  const quoted = quote === '"' || quote === "'" || quote === "`";
  const tail = text.slice(start, start + MAX_PATH_LENGTH);
  const length = tokenEnd - start;
  let ends: number[];
  if (quoted) {
    const close = tail.indexOf(quote);
    if (close < 0 || !tail.slice(0, close).includes("\n")) return null;
    ends = [close];
  } else {
    if (
      !/[\\/]/.test(tail.slice(0, length)) ||
      !/[ \n]/.test(text[tokenEnd] ?? "")
    )
      return null;
    ends = pathEnds(tail, length);
    if (ends.length < 2) return null;
  }

  // A hard break can replace a space or split a word. Keep the original
  // offsets so a click on the second half never opens a shorter prefix.
  const options: (PathTarget & { end: number })[] = [];
  for (const end of ends.reverse()) {
    const raw = tail.slice(0, end);
    const forms = raw.includes("\n")
      ? [raw.replace("\n", ""), raw.replace("\n", " ")]
      : [raw];
    for (const form of forms) {
      if (/[\u0000-\u001f\u007f]/.test(form)) continue;
      const target = pathLinkFromToken(form, 0, form.length, quoted);
      if (!target?.path) continue;
      options.push({
        path: target.path,
        line: target.line,
        column: target.column,
        end: start + end - (form.length - target.end),
      });
    }
  }
  const first = options[0];
  if (!first || first.end <= tokenEnd) return null;
  const uri = text.slice(start, first.end).replace("\n", " ");
  return { kind: "path", start, ...first, uri, alternatives: options.slice(1) };
}

function pathEnds(tail: string, end: number): number[] {
  const ends = [end];
  let hardBreak = false;
  let fileEnd = /[^\\/]\.[A-Za-z][A-Za-z0-9_-]{0,15}$/.test(tail.slice(0, end))
    ? 1
    : 0;
  while (ends.length < 12) {
    const word = /^( +|\n)([^\s"'\x60<>|,;()[\]{}*?=]+)/u.exec(tail.slice(end));
    if (!word || word[2].includes("://")) break;
    const hard = word[1] === "\n";
    if ((hard && hardBreak) || (!hard && word[2].startsWith("-"))) break;
    if (fileEnd && /[\\/]/.test(word[2]) && isPathShape(word[2], false)) break;
    if (/^(?:[A-Za-z]:|~|\.{1,2})[\\/]/.test(word[2])) break;
    if (/^[\\/]/.test(word[2])) {
      // Prefer two separate absolute paths unless a wrapped name with spaces
      // could continue at the separator.
      if (
        !hard ||
        fileEnd ||
        !tail.split("\n", 2).some((line) => line.includes(" "))
      )
        break;
    }
    hardBreak ||= hard;
    end += word[0].length;
    ends.push(end);
    const token = hard
      ? (tail.slice(0, end).replace("\n", "").split(" ").at(-1) ?? "")
      : word[2];
    if (/\.[\w-]+[.!:]?$|:\d+(?::\d+)?$/.test(token)) fileEnd = ends.length;
    else if (/[\\/]/.test(token)) fileEnd = 0;
    if (tail[end] !== "\n" && /[.:!]$|:\d+(?::\d+)?$/.test(token)) break;
  }
  // Avoid extending a complete file name into ordinary prose.
  return fileEnd ? ends.slice(0, fileEnd) : ends;
}
