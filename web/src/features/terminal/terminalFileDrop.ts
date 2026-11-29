import { commands } from "@/core/commands";
import { toast } from "@/ui/toast";
import { nativeDropClientPoint } from "@shared/lib/nativeDropPoint";
import { IS_WINDOWS } from "@shared/lib/platform";
import { shellDialect } from "@shared/lib/shellQuote";
import {
  ghosttyPtyIdForLeaf,
  pasteIntoGhosttySession,
} from "@shared/modules/terminal/ghostty/ghosttySession";
import { formatDroppedPaths } from "@shared/modules/terminal/lib/quoteShellPath";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { createSignal, onSettled } from "solid-js";

function leafAt(x: number, y: number) {
  const leaf = document
    .elementFromPoint(x, y)
    ?.closest<HTMLElement>("[data-terminal-drop-leaf]");
  if (!leaf) return null;
  const id = Number(leaf.dataset.terminalDropLeaf);
  return Number.isSafeInteger(id) ? id : null;
}

export function createTerminalFileDrop() {
  const [target, setTarget] = createSignal<number | null>(null);
  let active = true;

  function updateTarget(x: number, y: number) {
    const leaf = leafAt(x, y);
    setTarget(leaf);
    return leaf !== null;
  }

  function clearTarget() {
    setTarget(null);
  }

  function dropPath(paths: string[], x: number, y: number) {
    clearTarget();
    const leaf = leafAt(x, y);
    if (leaf === null || !paths.length) return false;
    const id = ghosttyPtyIdForLeaf(leaf);
    if (id === null) return false;
    // The shell name lookup can finish after a restart or a tab switch.
    const isCurrent = () =>
      active &&
      ghosttyPtyIdForLeaf(leaf) === id &&
      document.querySelector(`[data-terminal-drop-leaf="${leaf}"]`) !== null;
    void commands
      .ptySessionShell(id)
      .then((shell) => {
        if (!isCurrent()) return;
        const dialect = shellDialect(shell);
        if (dialect === null)
          throw new Error("File drops are unavailable for this shell.");
        pasteIntoGhosttySession(leaf, formatDroppedPaths(paths, dialect));
      })
      .catch((error: unknown) => {
        if (isCurrent()) toast.error(String(error));
      });
    return true;
  }

  onSettled(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent(({ payload }) => {
        if (!active) return;
        if (payload.type === "leave") {
          clearTarget();
          return;
        }
        const { x, y } = nativeDropClientPoint(
          payload.position,
          IS_WINDOWS,
          window.devicePixelRatio,
        );
        if (payload.type === "drop") dropPath(payload.paths, x, y);
        else updateTarget(x, y);
      })
      .then((cleanup) => {
        if (active) unlisten = cleanup;
        else cleanup();
      })
      .catch((error: unknown) =>
        console.error("[terax] drag-drop listen failed:", error),
      );
    return () => {
      active = false;
      unlisten?.();
    };
  });

  return { target, updateTarget, dropPath, clearTarget };
}
