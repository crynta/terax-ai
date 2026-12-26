import type { AgentEntity_Serialize, Tab_Serialize } from "@/core/commands";
import type { PaneCapabilities } from "@/features/panes";
import { createEffect, untrack } from "solid-js";
import { openReview, reviewTarget } from "./open";

type Pane = PaneCapabilities["terminal"];

/** Opens the card for what is on screen, and keeps it there from tab to tab. */
export function reviewDoor(options: {
  folder(): string | null | undefined;
  tab(): Tab_Serialize | undefined;
  pane(): Pane | undefined;
  agents(): Record<string, AgentEntity_Serialize> | undefined;
}) {
  const session = () => {
    const ptyId = options.pane()?.ptyId;
    if (ptyId === undefined) return;
    const entity = Object.values(options.agents() ?? {}).find(
      (agent) => agent.ptyId === ptyId,
    );
    return entity?.session?.state === "exited" ? undefined : entity?.session;
  };
  const working = () => session()?.state === "working";

  createEffect(
    () => {
      const tab = options.tab();
      return tab?.kind === "terminal"
        ? { id: tab.id, folder: options.folder() }
        : undefined;
    },
    (now, before) => {
      const target = untrack(reviewTarget);
      if (!target || !now?.folder) return;
      // A worker's checkout stays until another terminal comes to the front.
      if (target.agent && (!before || before.id === now.id)) return;
      if (target.folder !== now.folder || target.agent)
        openReview({
          folder: now.folder,
          follow: target.follow && untrack(working),
          focus: false,
          item: target.item,
        });
    },
  );

  return {
    open() {
      const folder = options.folder();
      if (folder) openReview({ folder, follow: working() });
    },
    /** The agent someone runs in the terminal on screen. */
    agent() {
      const current = session();
      const paste = options.pane()?.pasteText;
      if (!current || !paste) return;
      const { agent, state } = current;
      return {
        name: agent[0].toUpperCase() + agent.slice(1),
        asking: state === "needs-approval" || state === "needs-input",
        paste,
      };
    },
  };
}
