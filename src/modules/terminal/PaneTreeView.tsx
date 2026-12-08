import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { cn } from "@/lib/utils";
import type { PaneGap } from "@/modules/settings/store";
import type { TerminalSearchController } from "@/modules/terminal/search/TerminalSearchController";
import type { WorkspaceEnv } from "@/modules/workspace";
import {
  Fragment,
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useRef,
} from "react";
import { useTerminalDropStore } from "./lib/dropStore";
import { usePaneFlashStore } from "./lib/paneFlash";
import { usePaneDragStore } from "./lib/paneDrag";
import {
  ALL_EDGES,
  childEdges,
  type PaneEdges,
  paneCardRadii,
  paneGapPx,
} from "./lib/paneGap";
import { useLeafSubagents, useSubagentRail } from "./lib/subagentRail";
import {
  firstLeafSlotId,
  type PaneEdge,
  type PaneNode,
  type SplitDir,
} from "./lib/panes";
import {
  beginTerminalResizeInteraction,
  endTerminalResizeInteraction,
} from "./lib/terminalResizeInteraction";
import { PaneHeader } from "./PaneHeader";
import { TerminalPane, type TerminalPaneHandle } from "./TerminalPane";

type LeafBundle = {
  setRef: (h: TerminalPaneHandle | null) => void;
  onSearchReady: (leafId: number, addon: TerminalSearchController) => void;
  onCwd: (leafId: number, cwd: string) => void;
  onExit: (leafId: number, code: number) => void;
};

/** What a pane's header can do; framed tabs only. */
export type PaneFrameActions = {
  tabId: number;
  canSplit: boolean;
  onSplit: (leafId: number, dir: SplitDir) => void;
  onToggleZoom: (leafId: number) => void;
  onClose: (leafId: number) => void;
  onMove: (leafId: number, targetId: number, edge: PaneEdge | null) => void;
};

type Props = {
  node: PaneNode;
  env: WorkspaceEnv;
  tabVisible: boolean;
  activeLeafId: number;
  blocks: boolean;
  onFocusLeaf: (leafId: number) => void;
  getBundle: (leafId: number) => LeafBundle;
  nested?: boolean;
  /** How many panes the tab has. */
  paneCount?: number;
  /** The pane shown alone while the tab is zoomed. */
  zoomedLeafId?: number | null;
  /** Draw panes as framed cards with a header (Herdr's look). */
  frame?: PaneFrameActions;
  /** Space between framed panes. */
  gap?: PaneGap;
  /** Sides of the tab's pane area this subtree touches. */
  edges?: PaneEdges;
  /** A pane shown elsewhere (peeked): its place stays empty here. */
  excludeLeafId?: number | null;
};

export function PaneTreeView(props: Props) {
  const { node } = props;
  if (node.kind === "leaf") {
    const { env, tabVisible, activeLeafId, blocks, onFocusLeaf, getBundle } =
      props;
    const focused = node.id === activeLeafId;
    const b = getBundle(node.id);
    const paneCount = props.paneCount ?? 1;
    const zoomed = props.zoomedLeafId ?? null;
    const isZoomed = zoomed === node.id;
    const hidden = zoomed !== null && !isZoomed;
    const frame = props.frame;
    if (node.id === props.excludeLeafId) {
      return <div className="relative h-full w-full" />;
    }
    const focusLeaf = () => {
      if (!focused) onFocusLeaf(node.id);
    };
    const terminal = (
      <TerminalPane
        leafId={node.id}
        env={env}
        visible={tabVisible && !hidden}
        focused={focused}
        initialCwd={node.cwd}
        blocks={blocks}
        ref={b.setRef}
        onSearchReady={b.onSearchReady}
        onCwd={b.onCwd}
        onExit={b.onExit}
      />
    );
    const outer = cn(
      // A zoomed pane covers its tab. Nothing between it and the tab layer is
      // positioned, so `inset-0` is the whole tab; it stays transparent so the
      // shared terminal canvas behind it shows through.
      isZoomed ? "absolute inset-0 z-30" : "relative h-full w-full",
      hidden && "invisible",
    );

    if (!frame) {
      return (
        <div className={outer}>
          <div
            onMouseDownCapture={focusLeaf}
            // Catches focus from Tab, programmatic focus, or any path that
            // skips mousedown — keeps activeLeafId in sync with DOM focus.
            onFocus={focusLeaf}
            data-pane-leaf={node.id}
            className="relative h-full w-full"
          >
            {terminal}
            <DropOverlay leafId={node.id} />
            <PaneFlashOverlay
              leafId={node.id}
              placement={props.nested ? "edge" : "outside"}
            />
          </div>
        </div>
      );
    }

    const gap = props.gap ?? "8";
    // A zoomed pane covers the whole area, so it rounds like a lone one.
    const radii = paneCardRadii(
      gap,
      isZoomed ? ALL_EDGES : (props.edges ?? ALL_EDGES),
    );
    return (
      // The cell clips the card's outline shadow, which paints the gap colour
      // into the corners its rounding leaves (DOM above the terminal canvas
      // cannot paint a background behind the card's transparent body).
      <div className={cn(outer, "@container/cell flex overflow-hidden")}>
        <div
          data-pane-card={node.id}
          data-pane-tab={frame.tabId}
          onMouseDownCapture={focusLeaf}
          // Focus from Tab or programmatic focus keeps activeLeafId in sync too.
          onFocusCapture={focusLeaf}
          style={{ borderRadius: radii.map((r) => `${r}px`).join(" ") }}
          className={cn(
            "relative flex h-full min-w-0 flex-1 flex-col border shadow-[0_0_0_6px_var(--pane-canvas)] transition-colors duration-[var(--dur-fast)]",
            // The focus colour only tells panes apart, so one shown alone
            // (a lone pane, or the zoomed one) keeps the plain border. Without
            // gaps the panes form one sheet and only the focused one is outlined.
            focused && paneCount > 1 && zoomed === null
              ? "border-[var(--pane-focus)]"
              : gap === "off"
                ? "border-transparent"
                : "border-border",
          )}
        >
          <PaneHeader
            tabId={frame.tabId}
            leafId={node.id}
            cwd={node.cwd}
            zoomed={isZoomed}
            movable={paneCount > 1 && zoomed === null}
            canSplit={frame.canSplit}
            canZoom={paneCount > 1}
            onSplit={(dir) => frame.onSplit(node.id, dir)}
            onToggleZoom={() => frame.onToggleZoom(node.id)}
            onClose={() => frame.onClose(node.id)}
            onMove={(targetId, edge) => frame.onMove(node.id, targetId, edge)}
          />
          <div
            data-pane-leaf={node.id}
            className="relative min-h-0 w-full flex-1"
          >
            <div className="absolute inset-x-2.5 top-2 bottom-1.5">
              {terminal}
            </div>
            <DropOverlay leafId={node.id} />
          </div>
          <PaneDropZone leafId={node.id} />
          <PaneFlashOverlay leafId={node.id} placement="card" />
        </div>
        <RailSlot leafId={node.id} visible={tabVisible && !hidden} />
      </div>
    );
  }

  return (
    <ResizablePanelGroup
      orientation={node.dir === "row" ? "horizontal" : "vertical"}
    >
      {node.children.map((child, i) => {
        const slotId = firstLeafSlotId(child);
        return (
          <Fragment key={slotId}>
            {i > 0 && (
              <TerminalResizableHandle
                hidden={(props.zoomedLeafId ?? null) !== null}
                gap={props.frame !== undefined ? (props.gap ?? "8") : null}
                dir={node.dir}
              />
            )}
            <ResizablePanel id={`pane-slot-${slotId}`} minSize="10%">
              <PaneTreeView
                {...props}
                node={child}
                nested
                edges={childEdges(
                  props.edges ?? ALL_EDGES,
                  node.dir,
                  i,
                  node.children.length,
                )}
              />
            </ResizablePanel>
          </Fragment>
        );
      })}
    </ResizablePanelGroup>
  );
}

const RESIZE_KEYS = new Set([
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "ArrowUp",
  "End",
  "Home",
]);

function TerminalResizableHandle({
  hidden,
  gap,
  dir,
}: {
  hidden: boolean;
  /** Framed panes only; null for plain splits. */
  gap: PaneGap | null;
  dir: SplitDir;
}) {
  const interactionToken = useRef<object>({});
  const removePointerListeners = useRef<(() => void) | null>(null);

  const finish = useCallback(() => {
    removePointerListeners.current?.();
    removePointerListeners.current = null;
    endTerminalResizeInteraction(interactionToken.current);
  }, []);

  const startPointerInteraction = useCallback(() => {
    finish();
    beginTerminalResizeInteraction(interactionToken.current);
    const handlePointerEnd = () => finish();
    window.addEventListener("pointerup", handlePointerEnd, true);
    window.addEventListener("pointercancel", handlePointerEnd, true);
    removePointerListeners.current = () => {
      window.removeEventListener("pointerup", handlePointerEnd, true);
      window.removeEventListener("pointercancel", handlePointerEnd, true);
    };
  }, [finish]);

  useEffect(() => finish, [finish]);

  return (
    <ResizableHandle
      style={
        gap === null
          ? undefined
          : dir === "row"
            ? { width: paneGapPx(gap) }
            : { height: paneGapPx(gap) }
      }
      className={cn(
        gap === null
          ? "bg-border/50 transition-colors duration-[var(--dur-fast)] after:w-3 hover:bg-border"
          : gap === "off"
            ? // A 1 px line inside the sheet (globals.css), accented while dragged.
              "terax-pane-divider after:w-3 focus-visible:ring-0"
            : // The gap between framed cards, painted in the canvas colour.
              "bg-[var(--pane-canvas)] after:w-3 focus-visible:ring-0 data-[separator=active]:bg-[var(--pane-canvas)] data-[separator=hover]:bg-[var(--pane-canvas)]",
        hidden && "invisible",
      )}
      onPointerDownCapture={(event) => {
        if (event.button === 0) startPointerInteraction();
      }}
      onKeyDownCapture={(event) => {
        if (RESIZE_KEYS.has(event.key)) {
          beginTerminalResizeInteraction(interactionToken.current);
        }
      }}
      onKeyUpCapture={(event) => {
        if (RESIZE_KEYS.has(event.key)) finish();
      }}
      onBlur={finish}
    />
  );
}

const SubagentRail = lazy(() => import("./SubagentRail"));

/** Loads the sub-agent rail only once the user opened it and there is something to show. */
function RailSlot({ leafId, visible }: { leafId: number; visible: boolean }) {
  const open = useSubagentRail((s) => s.open[leafId] === true);
  const count = useLeafSubagents(leafId).length;
  if (!open || count === 0) return null;
  return (
    <Suspense fallback={null}>
      <SubagentRail leafId={leafId} tabVisible={visible} />
    </Suspense>
  );
}

const DROP_ZONE_BOX: Record<PaneEdge, string> = {
  left: "inset-y-1 left-1 w-[calc(50%-4px)]",
  right: "inset-y-1 right-1 w-[calc(50%-4px)]",
  top: "inset-x-1 top-1 h-[calc(50%-4px)]",
  bottom: "inset-x-1 bottom-1 h-[calc(50%-4px)]",
};

/** Where a pane dragged over this one would land. */
function PaneDropZone({ leafId }: { leafId: number }) {
  const edge = usePaneDragStore((s) =>
    s.drag?.target?.leafId === leafId ? s.drag.target.edge : undefined,
  );
  if (edge === undefined) return null;
  return (
    <div
      aria-hidden="true"
      className={cn(
        "pointer-events-none absolute z-20 rounded-[8px] border border-[var(--pane-focus)] bg-[color-mix(in_oklab,var(--pane-focus)_14%,transparent)]",
        edge === null ? "inset-1" : DROP_ZONE_BOX[edge],
      )}
    />
  );
}

function DropOverlay({ leafId }: { leafId: number }) {
  const active = useTerminalDropStore((s) => s.targetLeafId === leafId);
  if (!active) return null;
  return (
    <div className="pointer-events-none absolute inset-2 grid place-items-center rounded-lg border border-primary/45 bg-background/70 text-xs font-medium text-foreground shadow-lg backdrop-blur-sm">
      Drop file path here
    </div>
  );
}

// Clears the flash if its animation never ends (the window stayed inactive).
const PANE_FLASH_MAX_MS = 15_000;

function PaneFlashOverlay({
  leafId,
  placement,
}: {
  leafId: number;
  placement: "outside" | "edge" | "card";
}) {
  const flash = usePaneFlashStore((s) => s.flashes[leafId]);
  const clear = usePaneFlashStore((s) => s.clear);
  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => clear(leafId, flash.key), PANE_FLASH_MAX_MS);
    return () => clearTimeout(timer);
  }, [flash, leafId, clear]);
  if (!flash) return null;
  return (
    <div
      key={flash.key}
      aria-hidden="true"
      data-tone={flash.tone}
      data-placement={placement}
      className={cn(
        "terax-pane-flash pointer-events-none absolute z-30",
        placement === "outside"
          ? "-inset-x-2.5 -inset-y-[7px]"
          : placement === "card"
            ? "-inset-px"
            : "inset-0",
      )}
      onAnimationEnd={() => clear(leafId, flash.key)}
    />
  );
}
