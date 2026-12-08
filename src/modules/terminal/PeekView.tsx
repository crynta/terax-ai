import { displayAgent } from "@/modules/agents/lib/format";
import { AgentIcon } from "@/modules/agents/lib/agentIcon";
import type { WorkspaceEnv } from "@/modules/workspace";
import type { ComponentProps } from "react";
import { Glyph, Status, useLeafAgent } from "./PaneHeader";
import { PaneTreeView } from "./PaneTreeView";

type Props = {
  leafId: number;
  cwd: string | undefined;
  /** Where the pane lives: its tab's name, and the space when it is another one. */
  from: string;
  env: WorkspaceEnv;
  blocks: boolean;
  getBundle: ComponentProps<typeof PaneTreeView>["getBundle"];
  onGoTo: () => void;
  onClose: () => void;
};

const noop = () => {};

/**
 * A pane of another tab shown over the current one, after Herdr's peek: its
 * terminal is live and takes input, a bar on top says who it is and where it
 * lives, Go to switches there and the close button returns to the tab.
 */
export function PeekView({
  leafId,
  cwd,
  from,
  env,
  blocks,
  getBundle,
  onGoTo,
  onClose,
}: Props) {
  const agent = useLeafAgent(leafId);
  const [name, state] = agent ? agent.split("|") : [null, null];
  return (
    // Clips the card's outline shadow to the corners its rounding leaves; the
    // body stays transparent for the terminal canvas behind it.
    <div
      data-peek-view=""
      className="absolute inset-0 z-40 overflow-hidden"
      role="dialog"
      aria-label={`Peek: ${name ? displayAgent(name) : "Terminal"}`}
    >
      <div className="relative flex h-full w-full flex-col rounded-[10px] border border-[var(--pane-focus)] shadow-[0_0_0_6px_var(--pane-canvas)]">
        <div className="flex h-[34px] shrink-0 select-none items-center gap-2 border-b border-border px-3 text-[12px]">
          <span className="shrink-0 rounded-[5px] bg-[color-mix(in_oklab,var(--pane-focus)_18%,transparent)] px-1.5 py-px text-[10.5px] font-semibold uppercase tracking-[0.06em] text-[var(--pane-focus)]">
            Peek
          </span>
          {name ? (
            <AgentIcon agent={name} size={14} className="shrink-0" />
          ) : (
            <span className="text-muted-foreground">
              <Glyph name="terminal" />
            </span>
          )}
          <span className="max-w-[260px] shrink-0 truncate font-semibold text-foreground">
            {name ? displayAgent(name) : "Terminal"}
          </span>
          {state ? <Status state={state} /> : null}
          <span className="min-w-0 flex-1 truncate text-muted-foreground">
            from {from}
          </span>
          <button
            type="button"
            onClick={onGoTo}
            onMouseDown={(event) => event.preventDefault()}
            className="flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded-[5px] px-2 text-muted-foreground outline-none transition-colors hover:bg-foreground/[0.08] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
          >
            Go to
            <svg
              aria-hidden="true"
              viewBox="0 0 16 16"
              width={12}
              height={12}
              fill="none"
              stroke="currentColor"
              strokeWidth={1.4}
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d="M5 11 11 5M6 5h5v5" />
            </svg>
          </button>
          <button
            type="button"
            onClick={onClose}
            onMouseDown={(event) => event.preventDefault()}
            title="Close peek"
            aria-label="Close peek"
            className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-[5px] text-muted-foreground outline-none transition-colors hover:bg-foreground/[0.08] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
          >
            <Glyph name="close" />
          </button>
        </div>
        <div className="relative min-h-0 flex-1">
          <div className="absolute inset-x-2.5 top-2 bottom-1.5">
            <PaneTreeView
              node={{ kind: "leaf", id: leafId, cwd }}
              env={env}
              tabVisible
              activeLeafId={leafId}
              blocks={blocks}
              onFocusLeaf={noop}
              getBundle={getBundle}
              nested
            />
          </div>
        </div>
      </div>
    </div>
  );
}
