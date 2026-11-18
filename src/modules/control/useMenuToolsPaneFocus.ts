import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import {
  bindTerminalWindowFocus,
  terminalWindowFocused,
} from "@/modules/terminal/ghostty/renderScheduling";
import {
  createPaneFocusReporter,
  type PaneFocusReporter,
} from "./lib/paneFocusReport";

/**
 * Tells MenuTools which terminal pane the user is looking at, so it can mark
 * the finished agent sessions in that pane as checked. One local socket line
 * per pane change; nothing when MenuTools is not running.
 */
export function useMenuToolsPaneFocus(activeLeafId: number | null): void {
  const [windowFocused, setWindowFocused] = useState(terminalWindowFocused);
  const reporter = useRef<PaneFocusReporter | null>(null);

  useEffect(() => {
    const instance = createPaneFocusReporter((leafId) => {
      void invoke("menutools_pane_focused", { leafId }).catch(() => {});
    });
    reporter.current = instance;
    const unbind = bindTerminalWindowFocus(setWindowFocused);
    return () => {
      unbind();
      instance.dispose();
      reporter.current = null;
    };
  }, []);

  useEffect(() => {
    reporter.current?.update(activeLeafId, windowFocused);
  }, [activeLeafId, windowFocused]);
}
