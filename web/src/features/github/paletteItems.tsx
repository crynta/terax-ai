import type { WorkspaceEnv } from "@/core/commands";
import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { createFound } from "./createFound";
import { openItem } from "./door";
import { StateIcon } from "./icons";

type Row = { id: string; content(): JSX.Element; select(): void };

/** Pull requests and issues of the repository on screen, for the palette. */
export function paletteItems(options: {
  /** Nothing in the modes that have no place for them. */
  query(): string | undefined;
  folder(): string | null | undefined;
  env(): WorkspaceEnv | null | undefined;
  /** Closes the palette, then runs this. */
  close(then: () => void): void;
}) {
  const found = createFound(options);

  return () => {
    const now = found();
    if (!now?.hits.length) return;
    const { repo, first } = now;
    const rows = now.hits.map(
      (hit): Row => ({
        id: `github:${hit.number}`,
        content: () => (
          <>
            <Show when={hit.state} fallback={<span class="size-4 shrink-0" />}>
              {(state) => (
                <StateIcon
                  state={state()}
                  pull={hit.branch != null}
                  size={16}
                />
              )}
            </Show>
            <span class="truncate">{hit.title ?? "Pull request or issue"}</span>
            <span class="ml-auto shrink-0 pl-3 text-xs text-muted-foreground tabular-nums">
              #{hit.number}
            </span>
          </>
        ),
        select: () => {
          const folder = options.folder();
          options.close(() => openItem({ repo, number: hit.number }, folder));
        },
      }),
    );
    return { first, group: { key: "github", heading: "GitHub", rows } };
  };
}
