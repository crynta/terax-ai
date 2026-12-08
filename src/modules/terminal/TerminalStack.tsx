import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { envForSpace, useSpaces } from "@/modules/spaces";
import type { Tab } from "@/modules/tabs";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { TerminalSearchController } from "@/modules/terminal/search/TerminalSearchController";
import { lazy, Suspense, useEffect, useMemo, useRef } from "react";
import { selectLiveTerminals } from "./lib/liveTerminals";
import {
  findLeafCwd,
  leafIds,
  type PaneEdge,
  type SplitDir,
} from "./lib/panes";
import { usePaneZoomStore, zoomedLeaf } from "./lib/paneZoom";
import { usePeekStore } from "./lib/peek";
import {
  beginTerminalResizeInteraction,
  endTerminalResizeInteraction,
} from "./lib/terminalResizeInteraction";
import { setLeafFontScale, useLeafCell } from "./lib/leafGeometry";
import { whenSessionReady, writeToSession } from "./lib/terminalSessionApi";
import { PaneTreeView } from "./PaneTreeView";
import { PeekView } from "./PeekView";
import type { TerminalPaneHandle } from "./TerminalPane";

const BoardView = lazy(() => import("@/modules/orchestra/board/BoardView"));

type Props = {
  tabs: Tab[];
  activeId: number;
  /** Register/unregister handle by leaf id (not tab id). */
  registerHandle: (leafId: number, handle: TerminalPaneHandle | null) => void;
  onSearchReady: (leafId: number, addon: TerminalSearchController) => void;
  onCwd: (leafId: number, cwd: string) => void;
  onExit: (leafId: number, code: number) => void;
  onFocusLeaf: (tabId: number, leafId: number) => void;
  /** What pane headers do; without it panes are not framed. */
  paneActions?: PaneActions;
};

export type PaneActions = {
  /** Most panes a tab may hold. */
  maxPanes: number;
  split: (tabId: number, leafId: number, dir: SplitDir) => void;
  close: (tabId: number, leafId: number) => void;
  move: (
    tabId: number,
    leafId: number,
    targetId: number,
    edge: PaneEdge | null,
  ) => void;
  /** Show a pane's tab and focus the pane. */
  goTo: (tabId: number, leafId: number) => void;
};

type Bundle = {
  setRef: (h: TerminalPaneHandle | null) => void;
  onSearchReady: (leafId: number, addon: TerminalSearchController) => void;
  onCwd: (leafId: number, cwd: string) => void;
  onExit: (leafId: number, code: number) => void;
};

export function TerminalStack({
  tabs,
  activeId,
  registerHandle,
  onSearchReady,
  onCwd,
  onExit,
  onFocusLeaf,
  paneActions,
}: Props) {
  const spaces = useSpaces((s) => s.spaces);
  const terminals = useMemo(() => selectLiveTerminals(tabs), [tabs]);
  const zoom = usePaneZoomStore((s) => s.zoomed);
  const toggleZoom = usePaneZoomStore((s) => s.toggle);
  const paneFrames = usePreferencesStore((s) => s.paneFrames);
  const framed = paneFrames && paneActions !== undefined;
  const paneGap = usePreferencesStore((s) => s.paneGap);
  const peekLeaf = usePeekStore((s) => s.leafId);
  const closePeek = usePeekStore((s) => s.close);
  // A pane of another (non-board) tab; one in the shown tab is simply focused.
  const peekTab =
    peekLeaf === null
      ? undefined
      : terminals.find(
          (t) =>
            t.id !== activeId &&
            !t.board &&
            leafIds(t.paneTree).includes(peekLeaf),
        );

  // biome-ignore lint/correctness/useExhaustiveDependencies: switching tabs ends a peek
  useEffect(() => {
    closePeek();
  }, [activeId, closePeek]);
  useEffect(() => {
    if (peekLeaf !== null && !peekTab) closePeek();
  }, [peekLeaf, peekTab, closePeek]);

  const registerRef = useRef(registerHandle);
  const searchReadyRef = useRef(onSearchReady);
  const cwdRef = useRef(onCwd);
  const exitRef = useRef(onExit);
  useEffect(() => {
    registerRef.current = registerHandle;
  }, [registerHandle]);
  useEffect(() => {
    searchReadyRef.current = onSearchReady;
  }, [onSearchReady]);
  useEffect(() => {
    cwdRef.current = onCwd;
  }, [onCwd]);
  useEffect(() => {
    exitRef.current = onExit;
  }, [onExit]);

  const bundles = useRef(new Map<number, Bundle>());
  const getBundle = (leafId: number): Bundle => {
    let b = bundles.current.get(leafId);
    if (!b) {
      b = {
        setRef: (h) => registerRef.current(leafId, h),
        onSearchReady: (id, addon) => searchReadyRef.current(id, addon),
        onCwd: (id, cwd) => cwdRef.current(id, cwd),
        onExit: (id, code) => exitRef.current(id, code),
      };
      bundles.current.set(leafId, b);
    }
    return b;
  };

  useEffect(() => {
    const live = new Set<number>();
    for (const t of terminals)
      for (const id of leafIds(t.paneTree)) live.add(id);
    for (const id of bundles.current.keys()) {
      if (!live.has(id)) bundles.current.delete(id);
    }
  }, [terminals]);

  return (
    <div
      data-terminal-stack=""
      className={cn(
        "relative h-full w-full",
        // Behind the cards' headers and padding when no window canvas draws there
        // (WebGL fallback); the canvas itself clears to the same colour.
        framed && "bg-[var(--terminal-background,var(--background))]",
      )}
    >
      {/*
        The one canvas every WebGPU pane of this window draws into (WebGpuWindowCanvas). It is
        exempt from the app zoom like the panes, so its CSS pixels are real pixels, and it clips
        the canvas to the area. Tabs and panes above it are transparent where it shows through.
      */}
      <div
        data-terminal-area=""
        aria-hidden="true"
        className="zoom-exempt pointer-events-none absolute inset-0 overflow-hidden"
      />
      {terminals.map((t) => {
        // While peeking, the shown tab steps aside so the canvas draws only the peek.
        const tabVisible = t.id === activeId && !peekTab;
        const leaves = leafIds(t.paneTree);
        return (
          <div
            key={t.id}
            data-terminal-tab={t.id}
            className="absolute inset-0"
            style={{
              visibility: tabVisible ? "visible" : "hidden",
              pointerEvents: tabVisible ? "auto" : "none",
            }}
            aria-hidden={!tabVisible}
          >
            {t.board ? (
              <Suspense fallback={null}>
                <BoardView
                  run={t.board.run}
                  cwd={t.board.repo}
                  leaves={leafIds(t.paneTree)}
                  activeLeafId={t.activeLeafId}
                  renderLeaf={(leafId, visible) => (
                    <PaneTreeView
                      node={{
                        kind: "leaf",
                        id: leafId,
                        cwd: findLeafCwd(t.paneTree, leafId),
                      }}
                      env={envForSpace(t.spaceId, spaces)}
                      tabVisible={tabVisible && visible}
                      activeLeafId={t.activeLeafId}
                      blocks={false}
                      onFocusLeaf={(id) => onFocusLeaf(t.id, id)}
                      getBundle={getBundle}
                    />
                  )}
                  useLeafCell={useLeafCell}
                  writeToLeaf={writeToSession}
                  whenLeafReady={whenSessionReady}
                  setLeafFontScale={setLeafFontScale}
                  onResizing={(token, active) =>
                    active
                      ? beginTerminalResizeInteraction(token)
                      : endTerminalResizeInteraction(token)
                  }
                />
              </Suspense>
            ) : (
              <PaneTreeView
                node={t.paneTree}
                env={envForSpace(t.spaceId, spaces)}
                tabVisible={tabVisible}
                activeLeafId={t.activeLeafId}
                blocks={t.blocks ?? false}
                onFocusLeaf={(leafId) => onFocusLeaf(t.id, leafId)}
                getBundle={getBundle}
                paneCount={leaves.length}
                zoomedLeafId={zoomedLeaf(zoom[t.id], leaves, t.activeLeafId)}
                excludeLeafId={t === peekTab ? peekLeaf : null}
                gap={paneGap}
                frame={
                  framed && paneActions
                    ? {
                        tabId: t.id,
                        canSplit:
                          leaves.length < paneActions.maxPanes && !t.blocks,
                        onSplit: (leafId, dir) =>
                          paneActions.split(t.id, leafId, dir),
                        onToggleZoom: (leafId) => {
                          if (leafId !== t.activeLeafId)
                            onFocusLeaf(t.id, leafId);
                          toggleZoom(t.id, leaves);
                        },
                        onClose: (leafId) => paneActions.close(t.id, leafId),
                        onMove: (leafId, targetId, edge) =>
                          paneActions.move(t.id, leafId, targetId, edge),
                      }
                    : undefined
                }
              />
            )}
          </div>
        );
      })}
      {peekTab && peekLeaf !== null ? (
        <PeekView
          leafId={peekLeaf}
          cwd={findLeafCwd(peekTab.paneTree, peekLeaf)}
          from={peekFrom(peekTab, spaces)}
          env={envForSpace(peekTab.spaceId, spaces)}
          blocks={peekTab.blocks ?? false}
          getBundle={getBundle}
          onGoTo={() =>
            paneActions
              ? paneActions.goTo(peekTab.id, peekLeaf)
              : onFocusLeaf(peekTab.id, peekLeaf)
          }
          onClose={closePeek}
        />
      ) : null}
    </div>
  );
}

function peekFrom(
  tab: Tab,
  spaces: readonly { id: string; name: string }[],
): string {
  const label = labelFor(tab);
  const space = spaces.find((s) => s.id === tab.spaceId)?.name;
  return space ? `${label} in ${space}` : label;
}
