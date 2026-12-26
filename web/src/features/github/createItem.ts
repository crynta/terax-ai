import {
  commands,
  type GithubFiles_Serialize,
  type GithubItem_Serialize,
  type GithubProblem,
  type MergeMethod,
} from "@/core/commands";
import { createEffect, createSignal, onCleanup, onSettled } from "solid-js";
import { type ItemRef, nameOf } from "./lib/links";
import { asProblem } from "./lib/words";
import { forgetMine } from "./mine";

type Files = GithubFiles_Serialize & {
  /** The commit and the branch they were compared with. */
  of: string;
  head: string;
};
type Kept = { at: number; item: GithubItem_Serialize; files?: Files };

const MOST = 20;
const kept = new Map<string, Kept>();
const keyOf = ({ repo, number }: ItemRef) => `${nameOf(repo)}#${number}`;

function keep(ref: ItemRef, next: Kept) {
  const key = keyOf(ref);
  kept.delete(key);
  kept.set(key, next);
  if (kept.size > MOST) kept.delete(kept.keys().next().value as string);
}

/** Reads it once for a list, so opening it afterwards is instant. */
export async function readItem(ref: ItemRef) {
  const last = kept.get(keyOf(ref));
  if (last && Date.now() - last.at < 30_000) return last.item;
  const item = await commands.githubItem(ref.repo, ref.number);
  keep(ref, { at: Date.now(), item, files: last?.files });
  return item;
}

const CHECKS_MS = 20_000;
const STALE_MS = 30_000;
const FRESH_MS = 5_000;

/** How long until another look is worth it, while someone is looking. */
function nextLook({ state, pull }: GithubItem_Serialize, looks: number) {
  if (state !== "open" && state !== "draft") return;
  // GitHub works out conflicts only once it is asked, and then it is quick.
  if (pull?.mergeable === "checking")
    return Math.min(CHECKS_MS, 2_000 * 2 ** looks);
  return pull?.checks?.state === "running" ? CHECKS_MS : undefined;
}

export function createItem(ref: ItemRef) {
  const { repo, number } = ref;
  const last = kept.get(keyOf(ref));
  const [item, setItem] = createSignal(last?.item);
  const [files, setFiles] = createSignal(last?.files);
  const [problem, setProblem] = createSignal<GithubProblem>();
  const [reading, setReading] = createSignal(false);
  let at = last?.at ?? 0;
  let looks = 0;
  let looked = false;
  let alive = true;
  let busy: Promise<void> | undefined;
  let again = false;

  async function read() {
    // The palette may have read it a moment ago.
    const fresh = !looked && last && Date.now() - at < FRESH_MS;
    looked = true;
    const next = fresh ? last.item : await commands.githubItem(repo, number);
    if (!alive) return;
    if (!fresh) at = Date.now();
    setItem(next);
    const { pull } = next;
    let shown = kept.get(keyOf(ref))?.files;
    keep(ref, { at, item: next, files: shown });
    const of = pull ? `${pull.headSha} ${pull.base}` : "";
    if (pull && shown?.of !== of) {
      const { baseSha, headSha } = pull;
      const found = await commands.githubFiles(repo, number, baseSha, headSha);
      if (!alive) return;
      shown = { ...found, of, head: headSha };
      keep(ref, { at, item: next, files: shown });
      setFiles(shown);
    }
    setProblem(undefined);
  }

  /** One question at a time. A second one waits for the first to end. */
  function refresh(): Promise<void> {
    if (busy) {
      again = true;
      return busy;
    }
    setReading(true);
    busy = (async () => {
      let moves = 0;
      do {
        again = false;
        try {
          await read();
        } catch (error) {
          const problem = asProblem(error);
          // New commits came in between. Another look finds them.
          if (problem.kind === "moved" && moves++ < 2) again = true;
          else if (alive && problem.kind !== "dropped") setProblem(problem);
        }
      } while (again && alive);
    })().finally(() => {
      busy = undefined;
      if (alive) setReading(false);
    });
    return busy;
  }

  createEffect(item, (item) => {
    const wait = item && nextLook(item, looks);
    if (wait === undefined) {
      looks = 0;
      return;
    }
    looks += 1;
    let waiting = false;
    const look = () => {
      waiting = document.visibilityState === "hidden";
      if (!waiting) void refresh();
    };
    const timer = setTimeout(look, wait);
    const shown = () => waiting && look();
    document.addEventListener("visibilitychange", shown);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", shown);
    };
  });

  onSettled(() => {
    void refresh();
    const back = () => {
      if (Date.now() - at > STALE_MS) void refresh();
    };
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  });
  onCleanup(() => {
    alive = false;
  });

  /** Merges the commit the person looked at, then tells what became of it. */
  async function merge(method: MergeMethod, head: string) {
    try {
      await commands.githubMerge(repo, number, method, head);
    } finally {
      forgetMine(repo);
      await busy;
      await refresh();
    }
    return item();
  }

  return { item, files, problem, reading, refresh, merge };
}
