import {
  commands,
  type GithubFound_Serialize,
  type GithubRepo,
  type WorkspaceEnv,
} from "@/core/commands";
import { createEffect, createSignal } from "solid-js";
import { nameOf } from "./lib/links";
import { type Answer, askRepository, inTurn } from "./repository";

type Kept = { at: number; rows: readonly GithubFound_Serialize[] };

const LOOK_MS = 60_000;
const [mine, setMine] = createSignal<ReadonlyMap<string, Kept>>(new Map());
const asking = new Map<string, Promise<void>>();
/** The same as the signal, which only shows a change once it is on screen. */
let current: ReadonlyMap<string, Kept> = new Map();
function keep(name: string, next: Kept) {
  current = new Map(current).set(name, next);
  setMine(current);
}

/** After a merge the list is old at once. It stays until the next look. */
export function forgetMine(repo: GithubRepo) {
  const name = nameOf(repo);
  const last = current.get(name);
  if (last) keep(name, { ...last, at: 0 });
}

function lookAgain(repo: GithubRepo) {
  const name = nameOf(repo);
  const at = current.get(name)?.at ?? 0;
  if (Date.now() - at < LOOK_MS - 5_000) return;
  const running = asking.get(name);
  if (running) return running;
  const work = inTurn(() => commands.githubMine(repo))
    .then((rows) => keep(name, { at: Date.now(), rows }))
    // The last answer stays. The next look may work again.
    .catch(() => {})
    .finally(() => asking.delete(name));
  asking.set(name, work);
  return work;
}

/** The person's open pull requests in the repository of a folder. */
export function createMine(options: {
  folder(): string | null | undefined;
  env?(): WorkspaceEnv | null | undefined;
  /** Someone can see them. Nothing is asked otherwise. */
  shown(): boolean;
}) {
  const [repo, setRepo] = createSignal<GithubRepo>();
  const [signedOut, setSignedOut] = createSignal<string>();
  createEffect(
    () => (options.shown() ? options.folder() : undefined),
    (folder) => {
      if (!folder) return;
      let gone = false;
      const look = async () => {
        if (document.visibilityState === "hidden") return;
        const { repo, problem } = await inTurn(
          async (): Promise<Answer> =>
            gone ? {} : askRepository(folder, options.env?.()),
        );
        if (gone) return;
        setRepo(repo);
        setSignedOut(problem?.kind === "signedOut" ? problem.host : undefined);
        if (repo) await lookAgain(repo);
      };
      void look();
      const timer = setInterval(look, LOOK_MS);
      window.addEventListener("focus", look);
      return () => {
        gone = true;
        clearInterval(timer);
        window.removeEventListener("focus", look);
      };
    },
  );
  return {
    repo,
    signedOut,
    rows: () => {
      const here = repo();
      return (here && mine().get(nameOf(here))?.rows) ?? [];
    },
  };
}
