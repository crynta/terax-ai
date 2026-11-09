import { envForSpace, useSpaces } from "@/modules/spaces";
import type { Tab } from "@/modules/tabs";
import type { TerminalSearchController } from "@/modules/terminal/search/TerminalSearchController";
import { lazy, Suspense, useEffect, useMemo, useRef } from "react";
import { selectLiveTerminals } from "./lib/liveTerminals";
import { findLeafCwd, leafIds } from "./lib/panes";
import {
  beginTerminalResizeInteraction,
  endTerminalResizeInteraction,
} from "./lib/terminalResizeInteraction";
import { setLeafFontScale, useLeafCell } from "./lib/leafGeometry";
import { whenSessionReady, writeToSession } from "./lib/terminalSessionApi";
import { PaneTreeView } from "./PaneTreeView";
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
}: Props) {
  const spaces = useSpaces((s) => s.spaces);
  const terminals = useMemo(() => selectLiveTerminals(tabs), [tabs]);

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
    <div data-terminal-stack="" className="relative h-full w-full">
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
        const tabVisible = t.id === activeId;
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
              />
            )}
          </div>
        );
      })}
    </div>
  );
}
