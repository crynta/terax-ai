import {
  commands,
  type GithubFound_Serialize,
  type GithubRepo,
  type WorkspaceEnv,
} from "@/core/commands";
import { createEffect, createSignal } from "solid-js";
import { readItem } from "./createItem";
import { asProblem } from "./lib/words";
import { askRepository } from "./repository";

const WAIT_MS = 300;

type Asked = { number: number } | { words: string };
export type Hit = Pick<GithubFound_Serialize, "number"> &
  Partial<GithubFound_Serialize>;
/** A number alone, or words long enough to mean something. */
function asked(query: string): Asked | undefined {
  const text = query.trim();
  const number = /^#?([1-9]\d{0,8})$/.exec(text)?.[1];
  if (number) return { number: Number(number) };
  return text.length > 2 && /^[^#/>?]/.test(text) ? { words: text } : undefined;
}

/** Pull requests and issues of a folder's repository, by number or words. */
export function createFound(options: {
  query(): string | undefined;
  folder(): string | null | undefined;
  env?(): WorkspaceEnv | null | undefined;
}) {
  const [found, setFound] = createSignal<{
    repo: GithubRepo;
    query: string;
    first: boolean;
    hits: readonly Hit[];
  }>();

  createEffect(
    () => ({ query: options.query() ?? "", folder: options.folder() }),
    ({ query, folder }) => {
      const wanted = asked(query);
      // What was found stays while the same words get longer.
      setFound((last) =>
        last && wanted && !last.first && query.startsWith(last.query)
          ? last
          : undefined,
      );
      if (!wanted || !folder) return;
      let gone = false;
      const show = (repo: GithubRepo, hits: readonly Hit[]) => {
        if (!gone) setFound({ repo, query, first: "number" in wanted, hits });
      };
      const ask = async () => {
        const { repo } = await askRepository(folder, options.env?.());
        if (!repo || gone) return;
        if ("words" in wanted)
          return show(repo, await commands.githubSearch(repo, wanted.words));
        const { number } = wanted;
        // Enter works at once. Its title follows.
        show(repo, [{ number }]);
        await new Promise((done) => setTimeout(done, WAIT_MS));
        if (gone) return;
        try {
          const { title, state, pull } = await readItem({ repo, number });
          show(repo, [{ number, title, state, branch: pull?.head ?? null }]);
        } catch (error) {
          if (asProblem(error).kind === "notFound") show(repo, []);
        }
      };
      const timer = setTimeout(
        () => void ask().catch(() => {}),
        "words" in wanted ? WAIT_MS : 0,
      );
      return () => {
        gone = true;
        clearTimeout(timer);
      };
    },
  );

  return found;
}
