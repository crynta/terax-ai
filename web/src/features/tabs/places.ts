import { commands, type WorkspaceEnv } from "@/core/commands";
import { createSignal } from "solid-js";

export type Place = {
  /** The main checkout, which stands for the project. */
  root: string;
  /** The checkout the folder is in. */
  tree: string;
  branch: string | null;
};

const WAIT_MS = 300;
const homes =
  /^(?:\/|[A-Za-z]:\/?|\/Users\/[^/]+|\/home\/[^/]+|\/root|[A-Za-z]:\/Users\/[^/]+)$/;

export const tidy = (path: string) =>
  path.replaceAll("\\", "/").replace(/(?<=[^/:])\/+$/, "");
const inside = (path: string, root: string) =>
  path === root || path.startsWith(`${root}/`);

const [places, setPlaces] = createSignal<ReadonlyMap<string, Place | null>>(
  new Map(),
);
const queue = new Map<string, WorkspaceEnv | undefined>();
let waiting = false;

async function ask() {
  for (const [path, env] of queue) {
    let place: Place | null = null;
    try {
      const all = (await commands.gitWorktreeList(path, env ?? null))
        .filter(({ bare }) => !bare)
        .map((entry) => ({ ...entry, path: tidy(entry.path) }));
      const tree = all
        .filter((entry) => inside(path, entry.path))
        .sort((a, b) => b.path.length - a.path.length)[0];
      // Dotfiles in a home folder do not make everything below it a project.
      if (tree && !homes.test(tree.path))
        place = {
          root: all.find(({ isMain }) => isMain)?.path ?? tree.path,
          tree: tree.path,
          branch: tree.branch?.replace(/^refs\/heads\//, "") ?? null,
        };
    } catch {
      // Not in a repository.
    }
    queue.delete(path);
    const old = places().get(path);
    if (old === undefined || JSON.stringify(old) !== JSON.stringify(place))
      setPlaces((all) => new Map(all).set(path, place));
  }
  waiting = false;
}

/** Looks up what is not known yet, or everything again with `fresh`. */
export function findPlaces(
  paths: readonly string[],
  env: WorkspaceEnv | undefined,
  fresh = false,
) {
  for (const path of paths)
    if (fresh || places().get(path) === undefined) queue.set(path, env);
  if (!queue.size || waiting) return;
  waiting = true;
  setTimeout(() => void ask(), WAIT_MS);
}

/** Until the answer is there, the checkouts known so far give a good guess. */
export function placeOf(path: string): Place | undefined {
  const known = places().get(path);
  if (known !== undefined) return known ?? undefined;
  let best: Place | undefined;
  for (const place of places().values())
    if (
      place &&
      inside(path, place.tree) &&
      place.tree.length > (best?.tree.length ?? 0)
    )
      best = place;
  return best;
}
