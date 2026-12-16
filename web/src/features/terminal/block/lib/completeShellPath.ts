import { escapeForShell, unescapeForShell } from "@/core/shellQuote";
import {
  type Completion,
  type CompletionContext,
  type CompletionResult,
  startCompletion,
} from "@codemirror/autocomplete";
import { shellWordAt, type ShellWord } from "./shellWord";

type DirEntry = { name: string; kind: "file" | "dir" | "symlink" };
type PathParts = { directory: string; prefix: string };
export type PathResult = {
  options: Completion[];
  prefix: string;
  update: (token: string) => PathResult | null;
};

function pathParts(token: string, windows: boolean): PathParts | null {
  let path = unescapeForShell(token, windows);
  if (path === null) return null;
  if (windows) {
    path = path.replace(/\\/g, "/");
    // D:foo is relative to that drive's own working directory.
    if (/^[a-z]:(?!\/)/i.test(path)) return null;
  }
  const slash = path.lastIndexOf("/");
  return { directory: path.slice(0, slash + 1), prefix: path.slice(slash + 1) };
}

const WINDOWS_ROOT = /^(?:[a-z]:|\/\/[^/]+\/[^/]+)(?=\/|$)/i;

function resolveDir(
  directory: string,
  cwd: string,
  windows: boolean,
): string | null {
  if (!directory) return cwd;
  if (windows && WINDOWS_ROOT.test(directory)) return directory;
  const base = windows ? cwd.replace(/\\/g, "/") : cwd;
  if (!directory.startsWith("/"))
    return `${base.replace(/\/$/, "")}/${directory}`;
  if (!windows) return directory;
  // Wait for both parts of a UNC root before asking for a directory listing.
  if (directory.startsWith("//")) return null;

  // A rooted path uses the shell's current drive or share.
  const root = WINDOWS_ROOT.exec(base);
  return root ? root[0] + directory : null;
}

export async function completeShellPath(
  token: string,
  cwd: string,
  windows: boolean,
  isCurrent: () => boolean,
  list: (directory: string, showHidden: boolean) => Promise<DirEntry[]>,
): Promise<PathResult | null> {
  const parts = pathParts(token, windows);
  if (!parts) return null;
  const dir = resolveDir(parts.directory, cwd, windows);
  if (!dir) return null;
  let entries: DirEntry[];
  try {
    entries = await list(dir, parts.prefix.startsWith("."));
  } catch {
    return null;
  }
  if (!isCurrent()) return null;
  const initialPrefix = parts.prefix.toLowerCase();
  const matches: DirEntry[] = [];
  let truncated = false;
  for (const entry of entries) {
    if (!entry.name.toLowerCase().startsWith(initialPrefix)) continue;
    if (matches.length === 200) {
      truncated = true;
      break;
    }
    matches.push(entry);
  }
  matches.sort((a, b) => Number(b.kind === "dir") - Number(a.kind === "dir"));

  const build = (next: PathParts): PathResult => ({
    prefix: next.prefix,
    options: matches
      .filter((e) => e.name.toLowerCase().startsWith(next.prefix.toLowerCase()))
      .map((e) => {
        const isDir = e.kind === "dir";
        const label = e.name + (isDir ? "/" : "");
        const insert = escapeForShell(next.directory + label, windows);
        return {
          label,
          type: isDir ? "type" : "variable",
          apply: isDir
            ? (view, _completion, from, to) => {
                view.dispatch({
                  changes: { from, to, insert },
                  selection: { anchor: from + insert.length },
                });
                startCompletion(view);
              }
            : insert,
        };
      }),
    update: (nextToken) => {
      const nextParts = pathParts(nextToken, windows);
      if (
        !nextParts ||
        !isCurrent() ||
        nextParts.directory !== parts.directory ||
        nextParts.prefix.startsWith(".") !== parts.prefix.startsWith(".") ||
        !nextParts.prefix.toLowerCase().startsWith(initialPrefix) ||
        (truncated && nextParts.prefix !== parts.prefix)
      )
        return null;
      return build(nextParts);
    },
  });
  return build(parts);
}

export function pathCompletionResult(
  word: ShellWord,
  paths: PathResult,
  windows: boolean,
  isCurrent: () => boolean = () => true,
): CompletionResult {
  return {
    from: word.start,
    to: word.end,
    options: paths.options,
    filter: false,
    getMatch: () => (paths.prefix ? [0, paths.prefix.length] : []),
    update: (_result, from, _to, ctx: CompletionContext) => {
      const doc = ctx.state.doc.toString();
      const nextWord = shellWordAt(doc, ctx.pos, windows);
      if (
        !isCurrent() ||
        nextWord.start !== from ||
        unescapeForShell(doc.slice(nextWord.start, nextWord.end), windows) ===
          null
      )
        return null;
      const next = paths.update(nextWord.text);
      return next
        ? pathCompletionResult(nextWord, next, windows, isCurrent)
        : null;
    },
  };
}
