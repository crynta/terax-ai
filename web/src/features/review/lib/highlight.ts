import { type HighlightedNode, highlight } from "@/core/codeHighlight";
import { createSignal } from "solid-js";
import type { Hunk } from "./rows";

export type Piece = { text: string; cls: string };

const MAX_CHARS = 400_000;
const names: Record<string, string> = { dockerfile: "docker" };

export function languageOf(path: string) {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1) : names[name];
}

function linesOf(nodes: readonly HighlightedNode[]) {
  const lines: Piece[][] = [[]];
  for (const node of nodes)
    if (node.kind === "break") lines.push([]);
    else lines.at(-1)?.push({ text: node.value, cls: node.cls });
  return lines;
}

async function colour(hunk: Hunk, language: string) {
  const pieces: (Piece[] | undefined)[] = new Array(hunk.lines.length);
  for (const side of ["remove", "add"] as const) {
    const at = hunk.lines.flatMap((line, index) =>
      line.kind === side || line.kind === "context" ? [index] : [],
    );
    // Context lines are read with both sides and coloured by the new one.
    if (!at.some((index) => hunk.lines[index].kind === side) && side !== "add")
      continue;
    const text = at.map((index) => hunk.lines[index].text).join("\n");
    if (text.length > MAX_CHARS) return;
    const nodes = await highlight(text, language);
    if (!nodes) return;
    for (const [n, line] of linesOf(nodes).entries()) pieces[at[n]] = line;
  }
  return pieces;
}

type Coloured = (Piece[] | undefined)[] | undefined;
const known = new WeakMap<Hunk, () => Coloured>();

/** Colours a hunk the first time one of its lines comes into view. */
export function hunkColours(hunk: Hunk, path: string): () => Coloured {
  const found = known.get(hunk);
  if (found) return found;
  const [pieces, setPieces] = createSignal<Coloured>();
  known.set(hunk, pieces);
  const language = languageOf(path);
  if (language)
    void colour(hunk, language).then(
      (result) => result && setPieces(() => result),
      () => {},
    );
  return pieces;
}

/** Cuts coloured pieces at the edges of a marked part. */
export function mark(
  pieces: readonly Piece[],
  span: readonly [number, number] | undefined,
): (Piece & { marked: boolean })[] {
  if (!span) return pieces.map((piece) => ({ ...piece, marked: false }));
  const out: (Piece & { marked: boolean })[] = [];
  let at = 0;
  for (const { text, cls } of pieces) {
    const cuts = [span[0] - at, span[1] - at]
      .map((cut) => Math.min(text.length, Math.max(0, cut)))
      .sort((a, b) => a - b);
    const [from, to] = cuts;
    for (const [part, marked] of [
      [text.slice(0, from), false],
      [text.slice(from, to), true],
      [text.slice(to), false],
    ] as const)
      if (part) out.push({ text: part, cls, marked });
    at += text.length;
  }
  return out;
}
