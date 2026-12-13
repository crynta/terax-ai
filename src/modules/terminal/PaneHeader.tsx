import { Spinner } from "@/components/ui/spinner";
import { homeRelativePath } from "@/lib/homeRelativePath";
import { cn } from "@/lib/utils";
import { agentShownState } from "@/modules/agent-list/lib/agentList";
import { useAgentRegistry } from "@/modules/agent-list/registryStore";
import { AgentIcon } from "@/modules/agents/lib/agentIcon";
import { displayAgent } from "@/modules/agents/lib/format";
import { useShortcutHint } from "@/modules/shortcuts/lib/useShortcutLabel";
import { homeDir } from "@tauri-apps/api/path";
import {
  memo,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  useEffect,
} from "react";
import {
  cancelPaneDrag,
  dropZone,
  PANE_DRAG_THRESHOLD_PX,
  trackPaneDrag,
  usePaneDragStore,
} from "./lib/paneDrag";
import type { PaneEdge, SplitDir } from "./lib/panes";
import { useLeafSubagents, useSubagentRail } from "./lib/subagentRail";
import { ptyIdForLeaf } from "./lib/terminalSessionApi";

export const PANE_HEADER_HEIGHT = 30;

let cachedHome: string | null = null;
void homeDir()
  .then((home) => {
    cachedHome = home.replace(/\\/g, "/").replace(/\/+$/, "");
  })
  .catch(() => {});

/** "agent|state" for the pane's live agent, or null; a string keeps re-renders to real changes. */
export function useLeafAgent(leafId: number): string | null {
  return useAgentRegistry((s) => {
    const ptyId = ptyIdForLeaf(leafId);
    const entry = ptyId === null ? undefined : s.registry[ptyId];
    if (!entry) return null;
    const state = agentShownState(entry);
    return state ? `${entry.agent}|${state}` : null;
  });
}

// Herdr's pane icons (github.com/herdrdev/herdr-app, Apache-2.0).
const ICONS: Record<string, ReactNode> = {
  splitRight: (
    <>
      <rect x="2" y="3" width="12" height="10" rx="1.5" />
      <path d="M8 3v10" />
    </>
  ),
  splitDown: (
    <>
      <rect x="2" y="3" width="12" height="10" rx="1.5" />
      <path d="M2 8h12" />
    </>
  ),
  zoom: <path d="M9.5 2.5h4v4M6.5 13.5h-4v-4M13.5 2.5 9 7M2.5 13.5 7 9" />,
  unzoom: <path d="M13.5 6.5h-4v-4M2.5 9.5h4v4M9.5 6.5 14 2M6.5 9.5 2 14" />,
  close: <path d="M4 4l8 8M12 4l-8 8" />,
  terminal: <path d="M2.5 4.5 6 8l-3.5 3.5M8 12h5.5" />,
};

export function Glyph({ name }: { name: keyof typeof ICONS }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 16 16"
      width={14}
      height={14}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.3}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="shrink-0"
    >
      {ICONS[name]}
    </svg>
  );
}

function HeaderButton({
  label,
  hint,
  icon,
  onClick,
}: {
  label: string;
  hint?: string;
  icon: keyof typeof ICONS;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
      // Keeps keyboard focus in the terminal.
      onMouseDown={(event) => event.preventDefault()}
      title={hint ? `${label} (${hint})` : label}
      aria-label={label}
      className="flex size-[22px] shrink-0 cursor-pointer items-center justify-center rounded-[5px] text-muted-foreground outline-none transition-colors hover:bg-foreground/[0.08] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
    >
      <Glyph name={icon} />
    </button>
  );
}

export function Status({ state }: { state: string }) {
  if (state === "working") {
    return (
      <Spinner
        aria-label="Working"
        className="size-3 shrink-0 text-emerald-500"
      />
    );
  }
  if (state === "needs-you") {
    return (
      <span className="flex h-[18px] shrink-0 items-center rounded-[5px] bg-amber-500/15 px-1.5 text-[10.5px] font-semibold text-amber-500">
        Needs you
      </span>
    );
  }
  if (state === "done") {
    return (
      <span
        role="img"
        aria-label="Done"
        className="size-[7px] shrink-0 rounded-full bg-sky-500"
      />
    );
  }
  return null;
}

/** How many sub-agents work for the pane's agent; opens or closes the rail beside it. */
function SubagentChip({ leafId }: { leafId: number }) {
  const subs = useLeafSubagents(leafId);
  const open = useSubagentRail((s) => s.open[leafId] === true);
  const toggle = useSubagentRail((s) => s.toggle);
  const running = subs.filter((sub) => sub.state === "running").length;
  // Finished sub-agents stay readable in an open rail, but alone they are no
  // reason for a button: it shows while one runs or the rail is open.
  if (subs.length === 0 || (running === 0 && !open)) return null;
  const label = `${subs.length} sub-agent${subs.length === 1 ? "" : "s"}`;
  return (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation();
        toggle(leafId);
      }}
      onMouseDown={(event) => event.preventDefault()}
      aria-pressed={open}
      title={`${open ? "Hide" : "View all"} sub-agents${running > 0 ? ` (${running} running)` : ""}`}
      className={cn(
        "flex h-[20px] shrink-0 cursor-pointer items-center gap-1.5 rounded-[5px] border px-1.5 text-[11px] outline-none transition-colors focus-visible:ring-2 focus-visible:ring-primary/40",
        open
          ? "border-[var(--pane-focus)]/50 bg-[color-mix(in_oklab,var(--pane-focus)_14%,transparent)] text-foreground"
          : "border-border text-muted-foreground hover:text-foreground",
      )}
    >
      <svg
        aria-hidden="true"
        viewBox="0 0 16 16"
        width={12}
        height={12}
        fill="none"
        stroke="currentColor"
        strokeWidth={1.4}
        strokeLinecap="round"
      >
        <circle cx="4" cy="3.5" r="1.5" />
        <circle cx="12" cy="8" r="1.5" />
        <circle cx="12" cy="12.5" r="1.5" />
        <path d="M4 5v2.5c0 .5.5.5 1 .5h5.5M4 7.5V12c0 .5.5.5 1 .5h5.5" />
      </svg>
      {label}
      {running > 0 ? (
        <span className="text-emerald-500 tabular-nums">{running}</span>
      ) : null}
      <span aria-hidden="true" className="text-muted-foreground/70">
        {open ? "‹" : "›"}
      </span>
    </button>
  );
}

/** Press on the grip, drag onto another pane of the tab, release to move there. */
function startPaneDrag(
  event: ReactPointerEvent<HTMLElement>,
  tabId: number,
  leafId: number,
  onMove: (targetId: number, edge: PaneEdge | null) => void,
) {
  if (event.button !== 0) return;
  event.preventDefault();
  event.stopPropagation();
  const grip = event.currentTarget;
  const pointerId = event.pointerId;
  const startX = event.clientX;
  const startY = event.clientY;
  let moving = false;
  grip.setPointerCapture(pointerId);
  const { set } = usePaneDragStore.getState();

  const targetAt = (x: number, y: number) => {
    const card = document
      .elementFromPoint(x, y)
      ?.closest<HTMLElement>("[data-pane-card]");
    if (!card || card.dataset.paneTab !== String(tabId)) return null;
    const target = Number(card.dataset.paneCard);
    if (target === leafId) return null;
    const edge = dropZone(card.getBoundingClientRect(), x, y);
    return edge === undefined ? null : { leafId: target, edge };
  };

  const onPointerMove = (ev: PointerEvent) => {
    if (ev.pointerId !== pointerId) return;
    if (
      !moving &&
      Math.hypot(ev.clientX - startX, ev.clientY - startY) <
        PANE_DRAG_THRESHOLD_PX
    ) {
      return;
    }
    if (!moving) {
      moving = true;
      document.documentElement.style.cursor = "grabbing";
    }
    set({ tabId, leafId, target: targetAt(ev.clientX, ev.clientY) });
  };
  let ended = false;
  const end = (commit: boolean) => {
    if (ended) return;
    ended = true;
    release();
    window.removeEventListener("pointermove", onPointerMove, true);
    window.removeEventListener("pointerup", onPointerUp, true);
    window.removeEventListener("pointercancel", onCancel, true);
    grip.removeEventListener("lostpointercapture", onCancel);
    window.removeEventListener("keydown", onKeyDown, true);
    if (grip.hasPointerCapture(pointerId))
      grip.releasePointerCapture(pointerId);
    document.documentElement.style.cursor = "";
    const target = usePaneDragStore.getState().drag?.target ?? null;
    set(null);
    if (commit && moving && target) onMove(target.leafId, target.edge);
  };
  const onPointerUp = (ev: PointerEvent) => {
    if (ev.pointerId === pointerId) end(true);
  };
  const onCancel = (ev: PointerEvent) => {
    if (ev.pointerId === pointerId) end(false);
  };
  const onKeyDown = (ev: KeyboardEvent) => {
    if (ev.key !== "Escape") return;
    ev.preventDefault();
    ev.stopPropagation();
    end(false);
  };
  // On the window, not the grip: a grip that unmounts mid-drag (its pane
  // closed or zoomed) must not leave the drag, cursor and drop zone behind.
  const release = trackPaneDrag(leafId, () => end(false));
  window.addEventListener("pointermove", onPointerMove, true);
  window.addEventListener("pointerup", onPointerUp, true);
  window.addEventListener("pointercancel", onCancel, true);
  grip.addEventListener("lostpointercapture", onCancel);
  window.addEventListener("keydown", onKeyDown, true);
}

type Props = {
  tabId: number;
  leafId: number;
  cwd: string | undefined;
  zoomed: boolean;
  /** Other panes exist and the tab is not zoomed: the grip can move this one. */
  movable: boolean;
  canSplit: boolean;
  canZoom: boolean;
  onSplit: (dir: SplitDir) => void;
  onToggleZoom: () => void;
  onClose: () => void;
  onMove: (targetId: number, edge: PaneEdge | null) => void;
};

/**
 * A pane's header, after Herdr's: what runs there, its folder and status; on
 * hover a grip to drag the pane elsewhere and buttons to split, zoom and close.
 */
export const PaneHeader = memo(function PaneHeader({
  tabId,
  leafId,
  cwd,
  zoomed,
  movable,
  canSplit,
  canZoom,
  onSplit,
  onToggleZoom,
  onClose,
  onMove,
}: Props) {
  const agent = useLeafAgent(leafId);
  const dragging = usePaneDragStore((s) => s.drag?.leafId === leafId);
  // Losing the grip (unmount, or a zoom that makes the pane unmovable) ends its drag.
  // biome-ignore lint/correctness/useExhaustiveDependencies: a change of movable must end the drag too
  useEffect(() => () => cancelPaneDrag(leafId), [leafId, movable]);
  const splitRightHint = useShortcutHint("pane.splitRight");
  const splitDownHint = useShortcutHint("pane.splitDown");
  const zoomHint = useShortcutHint("pane.zoom");
  const closeHint = useShortcutHint("tab.close");
  const [name, state] = agent ? agent.split("|") : [null, null];
  return (
    <div
      style={{ height: PANE_HEADER_HEIGHT }}
      className="group/pane-head relative flex shrink-0 select-none items-center gap-2 border-b border-border px-2.5 text-[12px]"
    >
      {name ? (
        <AgentIcon agent={name} size={14} className="shrink-0" />
      ) : (
        <span className="text-muted-foreground">
          <Glyph name="terminal" />
        </span>
      )}
      <span className="max-w-[260px] shrink-0 truncate font-medium text-foreground">
        {name ? displayAgent(name) : "Terminal"}
      </span>
      <span
        className="min-w-0 flex-1 truncate text-muted-foreground"
        title={cwd}
      >
        {cwd ? homeRelativePath(cwd, cachedHome) : ""}
      </span>
      {state ? <Status state={state} /> : null}
      <SubagentChip leafId={leafId} />
      <div className="invisible flex shrink-0 items-center gap-0.5 group-focus-within/pane-head:visible group-hover/pane-head:visible">
        {movable ? (
          <button
            type="button"
            aria-label="Drag to move pane"
            title="Drag onto another pane: an edge places it there, the middle swaps"
            onPointerDown={(event) =>
              startPaneDrag(event, tabId, leafId, onMove)
            }
            onMouseDown={(event) => event.preventDefault()}
            className={cn(
              "flex size-[22px] shrink-0 cursor-grab items-center justify-center rounded-[5px] text-muted-foreground outline-none hover:bg-foreground/[0.08] hover:text-foreground active:cursor-grabbing",
              dragging && "visible",
            )}
          >
            <svg
              aria-hidden="true"
              viewBox="0 0 14 6"
              width={14}
              height={6}
              fill="currentColor"
            >
              <circle cx="2" cy="1" r="1" />
              <circle cx="7" cy="1" r="1" />
              <circle cx="12" cy="1" r="1" />
              <circle cx="2" cy="5" r="1" />
              <circle cx="7" cy="5" r="1" />
              <circle cx="12" cy="5" r="1" />
            </svg>
          </button>
        ) : null}
        {canSplit ? (
          <>
            <HeaderButton
              label="Split right"
              hint={splitRightHint}
              icon="splitRight"
              onClick={() => onSplit("row")}
            />
            <HeaderButton
              label="Split down"
              hint={splitDownHint}
              icon="splitDown"
              onClick={() => onSplit("col")}
            />
          </>
        ) : null}
        {canZoom ? (
          <HeaderButton
            label={zoomed ? "Restore panes" : "Zoom pane"}
            hint={zoomHint}
            icon={zoomed ? "unzoom" : "zoom"}
            onClick={onToggleZoom}
          />
        ) : null}
        <HeaderButton
          label="Close pane"
          hint={closeHint}
          icon="close"
          onClick={onClose}
        />
      </div>
    </div>
  );
});
