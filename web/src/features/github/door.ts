import type { GithubRepo, WorkspaceEnv } from "@/core/commands";
import { openReview } from "@/features/review/open";
import { createEffect, createSignal } from "solid-js";
import { type ItemRef, itemAt, PUBLIC_HOST } from "./lib/links";
import { askRepository } from "./repository";

export const openItem = (item: ItemRef, folder: string | null | undefined) =>
  openReview({ folder: folder ?? "", item });

/**
 * Opens the address of a pull request or issue in the panel. Says false for
 * any other address, and where `gh` is not ready, so it goes to the browser.
 */
export async function openItemLink(
  address: string,
  folder?: string | null,
  env?: WorkspaceEnv | null,
) {
  const item = itemAt(address);
  if (!item) return false;
  const { repo, problem } = folder ? await askRepository(folder, env) : {};
  if (problem?.kind === "noGh" || problem?.kind === "signedOut") return false;
  if (item.repo.host !== PUBLIC_HOST && item.repo.host !== repo?.host)
    return false;
  openItem(item, folder);
  return true;
}

/** What a text about a folder may open here. */
export type ItemDoor = {
  link(address: string): Promise<boolean>;
  /** Only where `#123` means something. */
  readonly number?: (number: number) => void;
};

export function itemDoor(folder: () => string | null | undefined): ItemDoor {
  const [repo, setRepo] = createSignal<GithubRepo>();
  createEffect(folder, (folder) => {
    let gone = false;
    setRepo(undefined);
    if (folder)
      void askRepository(folder).then(({ repo }) => {
        if (!gone) setRepo(repo);
      });
    return () => {
      gone = true;
    };
  });
  return {
    link: (address) => openItemLink(address, folder()),
    get number() {
      const here = repo();
      return (
        here && ((number: number) => openItem({ repo: here, number }, folder()))
      );
    },
  };
}
