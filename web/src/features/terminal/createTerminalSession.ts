import type { BeginEditorNavigation } from "@/features/panes";
import { terminalBackendFor } from "@/features/terminal/backend/selection";
import type { GhosttyTerminalModelApi } from "@/features/terminal/ghostty/GhosttyTerminalModel";
import {
  type GhosttySessionFailure,
  ghosttyBackendForLeaf,
  ghosttySessionActions,
  mountGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import { setTerminalBackgroundAlpha } from "@/features/terminal/ghostty/gpu/backgroundAlpha";
import type { TerminalSearchController } from "@/features/terminal/search/TerminalSearchController";
import { type Accessor, createEffect, createSignal, untrack } from "solid-js";
import { useTerminalSessionServices } from "./sessionServices";

type Options = {
  leafId: number;
  tabId: number;
  container: Accessor<HTMLDivElement | undefined>;
  visible: Accessor<boolean>;
  focused: Accessor<boolean>;
  initialCwd?: string;
  blocks: boolean;
  beginEditorNavigation?: BeginEditorNavigation;
  onExit?: (code: number) => void;
  onCwd?: (cwd: string) => void;
  onPty?: (id: number | undefined) => void;
  onSearchReady?: (search: TerminalSearchController) => void;
};

export function createTerminalSession(options: Options) {
  const [model, setModel] = createSignal<GhosttyTerminalModelApi | null>(null);
  const [error, setError] = createSignal<GhosttySessionFailure | null>(null);
  const { font, settings, services, themeRevision, backgroundAlpha } =
    useTerminalSessionServices(options.beginEditorNavigation);

  // Choose the renderer once for the life of this leaf.
  const backend =
    ghosttyBackendForLeaf(options.leafId) ??
    untrack(() => terminalBackendFor(settings().terminalRenderer));
  const actions = ghosttySessionActions(options.leafId);
  let mounted: ReturnType<typeof mountGhosttySession> | undefined;

  createEffect(options.container, (container) => {
    if (!container) return;
    const attachment = mountGhosttySession({
      leafId: options.leafId,
      tabId: options.tabId,
      backend,
      container,
      // The pane's cwd callback can update workspace state. The initial cwd
      // only applies to a newly created session.
      initialCwd: options.initialCwd,
      blocks: options.blocks,
      font: font(),
      services,
      callbacks: {
        onModel: setModel,
        onError: setError,
        onPty: options.onPty,
        onSearchReady: options.onSearchReady,
        onExit: options.onExit,
        onCwd: options.onCwd,
      },
    });
    mounted = attachment;
    attachment.setPresentation(options.visible(), options.focused());
    return () => {
      mounted = undefined;
      attachment.dispose();
    };
  });
  createEffect(
    () => [options.visible(), options.focused()] as const,
    ([visible, focused]) => {
      mounted?.setPresentation(visible, focused);
    },
  );
  createEffect(font, (next) => mounted?.setFont(next));
  createEffect(
    () =>
      [settings().terminalCursorBlink, settings().terminalCursorStyle] as const,
    ([blink, style]) => mounted?.setCursorOptions(blink, style),
  );
  createEffect(
    () => [themeRevision(), backgroundAlpha()] as const,
    ([, alpha]) => {
      // Shared by every pane; each session repaints itself with it.
      setTerminalBackgroundAlpha(alpha);
      const frame = requestAnimationFrame(actions.applyTheme);
      return () => cancelAnimationFrame(frame);
    },
  );
  return {
    ...actions,
    atEnd: () => model()?.scrollPosition().offset === 0,
    toEnd: () => void model()?.scrollToBottom(),
    backend,
    model,
    error,
    screenReader: () => settings().terminalScreenReader,
  };
}
