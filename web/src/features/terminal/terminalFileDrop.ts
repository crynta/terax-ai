import { commands, type WorkspaceEnv } from "@/core/commands";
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

function leafAt(x: number, y: number) {
  const leaf = document
    .elementFromPoint(x, y)
    ?.closest<HTMLElement>("[data-terminal-drop-leaf]");
  if (!leaf) return null;
  const id = Number(leaf.dataset.terminalDropLeaf);
  return Number.isSafeInteger(id) ? id : null;
}

export function workspacePath(
  path: string,
  workspace: WorkspaceEnv | undefined,
): string {
  if (workspace?.kind !== "wsl") return path;
  const normalized = path.replace(/\\/g, "/");
  const share = /^\/\/(?:wsl\.localhost|wsl\$)\/([^/]+)/i.exec(normalized);
  if (share && share[1].toLowerCase() === workspace.distro.toLowerCase()) {
    return normalized.slice(share[0].length) || "/";
  }
  if (!/^[a-z]:\//i.test(normalized)) return path;
  return normalized.replace(
    /^([a-z]):\//i,
    (_, drive: string) => `/mnt/${drive.toLowerCase()}/`,
  );
}

export function createTerminalFileDrop(
  options: { workspace?: () => WorkspaceEnv | undefined } = {},
) {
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
    const workspace = options.workspace?.();
    let lookup = pending.get(id);
    if (!lookup) {
      lookup = commands.ptySessionShell(id);
      pending.set(id, lookup);
      const clear = () => pending.delete(id);
      void lookup.then(clear, clear);
    }
    void lookup
      .then((shell) => {
        if (!isCurrent()) return;
        const dialect = shellDialect(shell);
        if (dialect === null)
          throw new Error("File drops are unavailable for this shell.");
        const converted = paths.map((path) => workspacePath(path, workspace));
        pasteIntoGhosttySession(leaf, formatDroppedPaths(converted, dialect));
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
