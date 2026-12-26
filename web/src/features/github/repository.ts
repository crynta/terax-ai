import {
  commands,
  type GithubProblem,
  type GithubRepo,
  type WorkspaceEnv,
} from "@/core/commands";
import { asProblem } from "./lib/words";

export type Answer = { repo?: GithubRepo; problem?: GithubProblem };
type Known = { at: number; answer?: Answer; asking?: Promise<Answer> };

const KEEP_MS = 5 * 60_000;
const MOST = 300;
const known = new Map<string, Known>();

const keyOf = (folder: string, env?: WorkspaceEnv | null) =>
  `${env?.kind === "wsl" ? env.distro : ""}\0${folder}`;

/** The repository on GitHub of a folder. Give `again` when a person asks. */
export function askRepository(
  folder: string,
  env?: WorkspaceEnv | null,
  again = false,
): Promise<Answer> {
  const key = keyOf(folder, env);
  const last = known.get(key);
  if (last?.asking) return last.asking;
  if (
    last?.answer &&
    Date.now() - last.at < KEEP_MS &&
    (last.answer.repo || !again)
  )
    return Promise.resolve(last.answer);
  const asking = commands
    .githubRepository(folder, env ?? null)
    .then(
      (repo): Answer => ({ repo }),
      (error): Answer => ({ problem: asProblem(error) }),
    )
    .then((answer) => {
      if (known.size > MOST) known.clear();
      known.set(key, { at: Date.now(), answer });
      return answer;
    });
  known.set(key, { at: Date.now(), answer: last?.answer, asking });
  return asking;
}

/** What is known without waiting. Asks when nothing is. */
export function knownRepository(folder: string, env?: WorkspaceEnv | null) {
  void askRepository(folder, env);
  return known.get(keyOf(folder, env))?.answer?.repo;
}

let last: Promise<unknown> = Promise.resolve();
/** One after another: a long list of folders must not start many programs. */
export function inTurn<T>(work: () => Promise<T>): Promise<T> {
  const next = last.then(work, work);
  last = next.catch(() => {});
  return next;
}
