import {
  resolveFontFamily,
  subscribeSymbolFonts,
  symbolFontEpoch,
} from "@/lib/fonts";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useSpaces } from "@/modules/spaces/lib/useSpaces";
import { useTerminalFont } from "@/modules/terminal/lib/useTerminalFont";
import type { TerminalSearchController } from "@/modules/terminal/search/TerminalSearchController";
import { currentWorkspaceEnv, workspaceScopeKey } from "@/modules/workspace";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { isAgentActivePty } from "../lib/agentActivity";
import { openPty } from "../lib/pty-bridge";
import type { GhosttyTerminalModelApi } from "./GhosttyTerminalModel";
import {
  type GhosttyBackend,
  type GhosttySessionFailure,
  type GhosttySessionServices,
  ghosttySessionActions,
  mountGhosttySession,
} from "./ghosttySession";
import type { TerminalFontSpec } from "./gpu/terminalVisuals";

export * from "./ghosttySession";

const services: GhosttySessionServices = {
  openPty,
  getPreferences: usePreferencesStore.getState,
  isAgentActive: isAgentActivePty,
  activateLink(link, context) {
    const workspace = { ...currentWorkspaceEnv() };
    const space = useSpaces.getState().activeId;
    const isCurrent = () =>
      context.isCurrent() &&
      useSpaces.getState().activeId === space &&
      workspaceScopeKey(currentWorkspaceEnv()) === workspaceScopeKey(workspace);
    const focus = () => {
      if (isCurrent()) context.focus();
    };
    void import("@/modules/terminal/lib/terminalLinks")
      .then(({ activateTerminalLink }) =>
        activateTerminalLink(link, { ...context, workspace, isCurrent, focus }),
      )
      .catch(focus);
  },
};

type Options = {
  leafId: number;
  backend: GhosttyBackend;
  container: React.RefObject<HTMLDivElement | null>;
  visible: boolean;
  focused: boolean;
  initialCwd?: string;
  blocks?: boolean;
  onExit?: (code: number) => void;
  onCwd?: (cwd: string) => void;
  onSearchReady?: (search: TerminalSearchController) => void;
};

export function useGhosttyTerminalSession({
  leafId,
  backend,
  container,
  visible,
  focused,
  initialCwd,
  blocks = false,
  onSearchReady,
  onExit,
  onCwd,
}: Options) {
  const [model, setModel] = useState<GhosttyTerminalModelApi | null>(null);
  const [error, setError] = useState<GhosttySessionFailure | null>(null);
  const { fontFamily, fontSize, fontWeight } = useTerminalFont();
  const letterSpacing = usePreferencesStore(
    (state) => state.terminalLetterSpacing,
  );
  const zoomLevel = usePreferencesStore((state) => state.zoomLevel);
  const symbols = useSyncExternalStore(subscribeSymbolFonts, symbolFontEpoch);
  const font = useMemo<TerminalFontSpec>(
    () => ({
      family: resolveFontFamily(fontFamily),
      size: Math.max(4, Math.round(fontSize * zoomLevel)),
      lineHeight: 1.2,
      letterSpacing,
      weight: fontWeight,
      symbols,
    }),
    [fontFamily, fontSize, fontWeight, letterSpacing, zoomLevel, symbols],
  );
  const fontRef = useRef(font);
  fontRef.current = font;
  const callbackRef = useRef({ onSearchReady, onExit, onCwd });
  callbackRef.current = { onSearchReady, onExit, onCwd };
  const initialCwdRef = useRef(initialCwd);
  const presentationRef = useRef({ visible, focused });
  presentationRef.current = { visible, focused };

  const attachment = useRef<ReturnType<typeof mountGhosttySession> | null>(
    null,
  );

  useEffect(() => {
    const mounted = mountGhosttySession({
      leafId,
      backend,
      container: container.current,
      initialCwd: initialCwdRef.current,
      blocks,
      font: fontRef.current,
      services,
      callbacks: {
        onModel: setModel,
        onError: setError,
        onSearchReady: (search) => callbackRef.current.onSearchReady?.(search),
        onExit: (code) => callbackRef.current.onExit?.(code),
        onCwd: (cwd) => callbackRef.current.onCwd?.(cwd),
      },
    });
    attachment.current = mounted;
    const presentation = presentationRef.current;
    mounted.setPresentation(presentation.visible, presentation.focused);
    const preferences = services.getPreferences();
    mounted.setCursorOptions(
      preferences.terminalCursorBlink,
      preferences.terminalCursorStyle,
    );
    return () => {
      attachment.current = null;
      mounted.dispose();
    };
  }, [leafId, backend, container, blocks]);

  useEffect(() => {
    void attachment.current?.setFont(font);
  }, [font]);

  useEffect(() => {
    attachment.current?.setPresentation(visible, focused);
  }, [visible, focused]);

  const cursorBlink = usePreferencesStore((state) => state.terminalCursorBlink);
  const cursorStyle = usePreferencesStore((state) => state.terminalCursorStyle);
  useEffect(() => {
    attachment.current?.setCursorOptions(cursorBlink, cursorStyle);
  }, [cursorBlink, cursorStyle]);

  const actions = useMemo(() => ghosttySessionActions(leafId), [leafId]);
  return useMemo(() => ({ error, model, ...actions }), [error, model, actions]);
}
