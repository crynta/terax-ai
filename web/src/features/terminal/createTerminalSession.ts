import type { BeginEditorNavigation } from "@/features/panes";
import {
  terminalBackendFor,
  terminalRendererReport,
} from "@/features/terminal/backend/selection";
import type { GhosttyTerminalModelApi } from "@/features/terminal/ghostty/GhosttyTerminalModel";
import {
  type GhosttySessionFailure,
  ghosttyBackendForLeaf,
  ghosttySessionActions,
  mountGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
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
  const { font, settings, services, themeRevision } =
    useTerminalSessionServices(options.beginEditorNavigation);

  // Choose the renderer once for the life of this leaf.
  let benchWebGpuUnavailable = false;
  const backend =
    ghosttyBackendForLeaf(options.leafId) ??
    untrack(() => {
      const setting = settings().terminalRenderer;
      if (__TERAX_BENCH__) {
        const choice = terminalRendererReport(setting);
        benchWebGpuUnavailable = choice.preferred !== choice.resolved;
        return choice.resolved;
      }
      return terminalBackendFor(setting);
    });
  const actions = ghosttySessionActions(options.leafId);
  let mounted: ReturnType<typeof mountGhosttySession> | undefined;

  createEffect(options.container, (container) => {
    if (!container) return;
    const attachment = mountGhosttySession({
      leafId: options.leafId,
      tabId: options.tabId,
      backend,
      ...(__TERAX_BENCH__ && { benchWebGpuUnavailable }),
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
  createEffect(themeRevision, () => {
    const frame = requestAnimationFrame(actions.applyTheme);
    return () => cancelAnimationFrame(frame);
  });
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
