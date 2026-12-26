import type { Patch } from "./rows";
import { isGenerated, type ReviewFile } from "./files";

export type Spot = { path: string; hunk: string };

const added = (patch: Patch | undefined, before: Patch | undefined) => {
  const known = new Map<string, number>();
  const content = (hunk: Patch["hunks"][number]) =>
    hunk.lines
      .filter((line) => line.kind !== "context")
      .map((line) => `${line.kind}${line.text}`)
      .join("\n");
  for (const hunk of before?.hunks ?? [])
    known.set(content(hunk), (known.get(content(hunk)) ?? 0) + 1);
  return (patch?.hunks ?? []).filter((hunk) => {
    const text = content(hunk);
    const left = known.get(text) ?? 0;
    if (left) known.set(text, left - 1);
    return !left;
  });
};

/**
 * What an agent just changed. Hunks that only moved because of an edit above
 * them do not count. Generated files count only when nothing else changed.
 */
export function newest(
  files: readonly ReviewFile[],
  patch: (path: string) => Patch | undefined,
  before: (path: string) => Patch | undefined,
): { spot?: Spot; fresh: Set<string> } {
  const fresh = new Set<string>();
  let spot: Spot | undefined;
  let generated: Spot | undefined;
  for (const file of files) {
    if (patch(file.path) === before(file.path)) continue;
    for (const hunk of added(patch(file.path), before(file.path))) {
      fresh.add(`${file.path}\0${hunk.id}`);
      if (isGenerated(file.path))
        generated = { path: file.path, hunk: hunk.id };
      else spot = { path: file.path, hunk: hunk.id };
    }
  }
  return { spot: spot ?? generated, fresh };
}

export type Following = {
  on: boolean;
  /** Someone looks at something else. The view stays until they resume. */
  paused: boolean;
};

export type FollowEvent = "toggle" | "touch" | "resume";

export function followNext(state: Following, event: FollowEvent): Following {
  if (event === "toggle")
    return state.on && !state.paused
      ? { on: false, paused: false }
      : { on: true, paused: false };
  if (event === "resume") return { on: true, paused: false };
  return state.on && !state.paused ? { on: true, paused: true } : state;
}
