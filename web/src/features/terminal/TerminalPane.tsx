import type { PaneAgent } from "@/core/commands";
import type { BeginEditorNavigation } from "@/features/panes";
import { ghosttyBlocks } from "@/features/terminal/ghostty/blockSessionRegistry";
import { ghosttyBlockGeometry } from "@/features/terminal/ghostty/ghosttySession";
import type { TerminalSearchController } from "@/features/terminal/search/TerminalSearchController";
import {
  createSignal,
  Loading,
  lazy,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { createTerminalSession } from "./createTerminalSession";

const AccessibleOutput = lazy(() => import("./TerminalAccessibleOutput"));
const BlockOverlay = lazy(() => import("./TerminalBlockOverlay"));
const ReturnedAgent = lazy(() => import("./ReturnedAgent"));

export type TerminalPaneHandle = {
  writeAtPrompt(data: string, stillFocused?: () => boolean): Promise<boolean>;
  focus(): void;
  getSelection(): string | null;
  /** The newest output is on screen. */
  atEnd(): boolean;
  toEnd(): void;
};

export type TerminalPaneProps = {
  leafId: number;
  tabId: number;
  dropTarget?: boolean;
  visible: boolean;
  focused?: boolean;
  initialCwd?: string;
  /** The agent that ran here when Terax closed. */
  returned?: PaneAgent | null;
  blocks?: boolean;
  registerHandle?(leafId: number, handle: TerminalPaneHandle | null): void;
  onPty?: (id: number | undefined) => void;
  onSearchReady?(leafId: number, controller: TerminalSearchController): void;
  onExit?(leafId: number, code: number): void;
  onCwd?(leafId: number, cwd: string): void;
  onAttachToChat?(text: string): void;
  beginEditorNavigation?: BeginEditorNavigation;
};

export function TerminalPane(props: TerminalPaneProps) {
  const [container, setContainer] = createSignal<HTMLDivElement>();
  let pane!: HTMLDivElement;
  const { leafId, tabId, blocks, initialCwd } = untrack(() => ({
    leafId: props.leafId,
    tabId: props.tabId,
    blocks: props.blocks ?? false,
    initialCwd: props.initialCwd,
  }));
  const focused = () => props.focused ?? true;
  const session = createTerminalSession({
    leafId,
    tabId,
    blocks,
    initialCwd,
    beginEditorNavigation: props.beginEditorNavigation,
    container,
    visible: () => props.visible,
    focused,
    onPty: props.onPty,
    onSearchReady: (controller) => props.onSearchReady?.(leafId, controller),
    onExit: (code) => props.onExit?.(leafId, code),
    onCwd: (cwd) => props.onCwd?.(leafId, cwd),
  });

  onSettled(() => {
    props.registerHandle?.(leafId, session);
    return () => props.registerHandle?.(leafId, null);
  });
  onSettled(() => {
    if (!blocks) return;
    let down: { id: number; x: number; y: number } | undefined;
    const pointerDown = (event: PointerEvent) => {
      down =
        event.button === 0 &&
        event.detail <= 1 &&
        !event.shiftKey &&
        !event.altKey &&
        !event.metaKey &&
        !event.ctrlKey &&
        event.target instanceof Node &&
        container()?.contains(event.target)
          ? { id: event.pointerId, x: event.clientX, y: event.clientY }
          : undefined;
    };
    const clearDown = () => {
      down = undefined;
    };
    // Pointer events need not supply a click count. The compatibility
    // mousedown still distinguishes word and line selection.
    const mouseDown = (event: MouseEvent) => {
      if (event.detail > 1) clearDown();
    };
    const pointerUp = (event: PointerEvent) => {
      const origin = down;
      clearDown();
      if (
        !(event.target instanceof Node) ||
        !container()?.contains(event.target)
      ) {
        return;
      }
      const state = ghosttyBlocks(leafId);
      if (
        origin?.id === event.pointerId &&
        Math.hypot(event.clientX - origin.x, event.clientY - origin.y) <= 4 &&
        state?.model &&
        !state.model.trackedSelection?.()
      ) {
        const geometry = ghosttyBlockGeometry(leafId);
        if (geometry && geometry.height > 0) {
          const row = Math.floor(
            (event.clientY - geometry.top) / geometry.height,
          );
          if (row >= 0 && row < state.model.rows) {
            state.controller?.selectAtLine(
              state.model.bufferLineAtViewportRow(row),
            );
          }
        }
      }
      if (state?.getMode() === "prompt") state.focus?.();
    };
    pane.addEventListener("pointerdown", pointerDown, true);
    pane.addEventListener("mousedown", mouseDown, true);
    pane.addEventListener("pointerup", pointerUp);
    pane.addEventListener("pointercancel", clearDown);
    pane.addEventListener("lostpointercapture", clearDown);
    return () => {
      pane.removeEventListener("pointerdown", pointerDown, true);
      pane.removeEventListener("mousedown", mouseDown, true);
      pane.removeEventListener("pointerup", pointerUp);
      pane.removeEventListener("pointercancel", clearDown);
      pane.removeEventListener("lostpointercapture", clearDown);
    };
  });

  return (
    <div
      ref={pane}
      class="zoom-exempt relative h-full w-full overflow-hidden"
      style={{
        visibility: props.visible ? "visible" : "hidden",
        "pointer-events": props.visible ? "auto" : "none",
      }}
      data-terminal-backend={session.backend}
      data-terminal-drop-leaf={props.visible ? leafId : undefined}
    >
      <div ref={setContainer} class="absolute inset-0" />
      <Show when={session.screenReader() && session.model()}>
        {(model) => (
          <Loading>
            <AccessibleOutput
              model={model()}
              visible={props.visible}
              focused={focused()}
              onExit={session.focus}
            />
          </Loading>
        )}
      </Show>
      {blocks && (
        <Loading>
          <BlockOverlay
            leafId={leafId}
            visible={props.visible}
            onAttachToChat={props.onAttachToChat}
          />
        </Loading>
      )}
      <Show when={props.visible && session.model() && props.returned}>
        {(agent) => (
          <Loading>
            <ReturnedAgent
              leafId={leafId}
              session={agent().key}
              wanted={agent().wanted}
              cwd={props.initialCwd}
              write={session.writeAtPrompt}
              focus={session.focus}
            />
          </Loading>
        )}
      </Show>
      <Show when={props.visible && props.dropTarget}>
        <div class="pointer-events-none absolute inset-2 grid place-items-center rounded-lg border border-primary/45 bg-background/70 text-xs font-medium text-foreground shadow-lg backdrop-blur-sm">
          Drop to insert the path
        </div>
      </Show>
      <Show when={session.error()}>
        {(error) => (
          <div
            role="alert"
            class="absolute inset-0 z-10 flex flex-col items-center justify-center gap-3 bg-background p-6 text-center text-sm"
          >
            <strong>
              {error().kind === "renderer"
                ? "Unable to display terminal"
                : "Unable to start terminal"}
            </strong>
            <p class="max-w-md break-words text-muted-foreground">
              {error().message}
            </p>
            <Show when={error().kind === "renderer"}>
              <p class="text-muted-foreground">
                Your terminal session is preserved. Retry to restore its
                display.
              </p>
            </Show>
            <button
              type="button"
              class="rounded-md border px-3 py-1.5 hover:bg-accent focus-visible:outline-2"
              onClick={session.retry}
            >
              {error().kind === "renderer" ? "Retry display" : "Retry"}
            </button>
          </div>
        )}
      </Show>
    </div>
  );
}
