import { commands } from "@/core/commands";
import { toast } from "@/ui/toast";
import { nativeDropClientPoint } from "@/core/nativeDropPoint";
import { IS_WINDOWS } from "@/core/platform";
import { shellDialect } from "@/core/shellQuote";
import {
  ghosttyPtyIdForLeaf,
  pasteIntoGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import { formatDroppedPaths } from "@/features/terminal/lib/quoteShellPath";
import { isTauri } from "@tauri-apps/api/core";
import { listenWindowFileDrop } from "@/core/windowFileDrop";
import { createSignal, onCleanup, onSettled } from "solid-js";

/** An agent that is the terminal's own program. */
const AGENT = /(^|[\\/])(claude|codex)(\.\w+)?$/i;

/** Where macOS leaves a picture that was dropped before it was saved. */
const PASSING = /\/TemporaryItems\//;

/** Such a file is soon gone and no program may read it, so take a copy now. */
const lasting = (paths: string[]) =>
  paths.some((path) => PASSING.test(path))
    ? commands.terminalDropPaths(paths).catch(() => paths)
    : paths;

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
  const pending = new Map<number, Promise<string>>();
  let active = true;
  onCleanup(() => {
    active = false;
    pending.clear();
  });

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
    if (!active || leaf === null || !paths.length) return false;
    const id = ghosttyPtyIdForLeaf(leaf);
    if (id === null) return false;
    // The shell name lookup can finish after a restart or a tab switch.
    const isCurrent = () =>
      active &&
      ghosttyPtyIdForLeaf(leaf) === id &&
      document.querySelector(`[data-terminal-drop-leaf="${leaf}"]`) !== null;
    // Callbacks on the same lookup run in drop order, independently per PTY.
    let lookup = pending.get(id);
    if (!lookup) {
      lookup = commands.ptySessionShell(id);
      pending.set(id, lookup);
      const clear = () => pending.delete(id);
      void lookup.then(clear, clear);
    }
    // Before the lookup: the file may not wait for it.
    const settled = lasting(paths);
    void lookup
      .then(async (shell) => {
        const files = settled instanceof Promise ? await settled : settled;
        if (!isCurrent()) return;
        const dialect =
          shellDialect(shell) ??
          // A continued agent runs without a shell and reads the path itself.
          (AGENT.test(shell) ? (IS_WINDOWS ? "powershell" : "posix") : null);
        if (dialect === null)
          throw new Error("File drops are unavailable for this shell.");
        pasteIntoGhosttySession(leaf, formatDroppedPaths(files, dialect));
      })
      .catch((error: unknown) => {
        if (isCurrent()) toast.error(String(error));
      });
    return true;
  }

  onSettled(() => {
    if (!isTauri()) return;
    return listenWindowFileDrop(
      (payload) => {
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
      },
      (error) =>
        console.error("Could not listen for terminal file drops", error),
    );
  });

  return { target, updateTarget, dropPath, clearTarget };
}
