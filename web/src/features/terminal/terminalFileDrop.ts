import { commands, type WorkspaceEnv } from "@/core/commands";
import { nativeDropClientPoint } from "@/core/nativeDropPoint";
import { IS_WINDOWS } from "@/core/platform";
import { type ShellDialect, shellDialect } from "@/core/shellQuote";
import { listenWindowFileDrop } from "@/core/windowFileDrop";
import {
  ghosttyDropTarget,
  ghosttyPtyIdForLeaf,
  pasteIntoGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import { formatDroppedPaths } from "@/features/terminal/lib/quoteShellPath";
import { prepareWslDrop } from "@/features/terminal/lib/wslDrop";
import { toast } from "@/ui/toast";
import { isTauri } from "@tauri-apps/api/core";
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
  return Number.isSafeInteger(id) ? { id, element: leaf } : null;
}

function validPaths(paths: readonly string[]) {
  if (
    paths.length &&
    paths.every((path) => path && !/[\p{Cc}\p{Zl}\p{Zp}]/u.test(path))
  )
    return true;
  toast.error("Cannot paste empty paths or paths with control characters.");
  return false;
}

type DropFocus = {
  spaceId: string;
  tabId: number;
  activeTabId: number | null;
  activeLeafId: number;
};

type DropQueue = {
  target: NonNullable<ReturnType<typeof ghosttyDropTarget>>;
  input: Element | null;
  focusedLeaf?: number;
  jobs: Array<{
    current(): boolean;
    deliver(dialect: ShellDialect): void | Promise<void>;
  }>;
};

export function createTerminalFileDrop(
  options: {
    workspace?: () => WorkspaceEnv | undefined;
    focus?: (leaf: number) => DropFocus | undefined;
  } = {},
) {
  const [target, setTarget] = createSignal<number | null>(null);
  const pending = new Map<number, DropQueue>();
  let active = true;
  // Leaving and returning to the same input must not revive old drops.
  // Pasting can synchronously focus its own split, preserving that queue only.
  let pasting: DropQueue | undefined;
  const cancel = () => {
    for (const [id, queue] of pending)
      if (queue !== pasting) pending.delete(id);
  };
  document.addEventListener("focusin", cancel, true);
  document.addEventListener("focusout", cancel, true);
  window.addEventListener("blur", cancel);
  onCleanup(() => {
    document.removeEventListener("focusin", cancel, true);
    document.removeEventListener("focusout", cancel, true);
    window.removeEventListener("blur", cancel);
    active = false;
    pending.clear();
  });

  function updateTarget(x: number, y: number) {
    const leaf = leafAt(x, y);
    setTarget(leaf?.id ?? null);
    return leaf !== null;
  }

  function clearTarget() {
    setTarget(null);
  }

  async function deliver(id: number, queue: DropQueue) {
    try {
      const shell = await commands.ptySessionShell(id);
      // A continued agent runs without a shell and reads the path itself.
      const dialect =
        shellDialect(shell) ??
        (AGENT.test(shell) ? (IS_WINDOWS ? "powershell" : "posix") : null);
      if (!dialect)
        throw new Error("File drops are unavailable for this shell.");
      for (const job of queue.jobs) {
        if (!job.current()) continue;
        try {
          const result = job.deliver(dialect);
          if (result) await result;
        } catch (error) {
          if (job.current()) toast.error(String(error));
        }
      }
    } catch (error) {
      if (queue.jobs.some((job) => job.current())) toast.error(String(error));
    } finally {
      if (pending.get(id) === queue) pending.delete(id);
    }
  }

  function dropPath(paths: string[], x: number, y: number) {
    clearTarget();
    const hit = leafAt(x, y);
    if (!active || !hit || !paths.length) return false;
    const { id: leaf, element } = hit;
    const id = ghosttyPtyIdForLeaf(leaf);
    const insertWhenReady = ghosttyDropTarget(leaf);
    if (id === null || !insertWhenReady) return false;
    const focus = options.focus?.(leaf);
    const origin = options.workspace?.();
    if (options.focus && (!focus || !origin)) return false;
    if (!validPaths(paths)) return true;

    const workspace = origin && { ...origin };
    let plan: ReturnType<typeof prepareWslDrop> | undefined;
    if (workspace?.kind === "wsl") {
      try {
        plan = prepareWslDrop(paths, workspace.distro);
      } catch (error) {
        toast.error(String(error));
        return true;
      }
    }
    // A temporary screenshot can disappear before an earlier drop finishes.
    const files = plan ? paths : lasting(paths);
    const input = document.activeElement;
    const previous = pending.get(id);
    const queue: DropQueue =
      previous?.input === input && previous.target === insertWhenReady
        ? previous
        : { target: insertWhenReady, input, jobs: [] };
    pending.set(id, queue);
    const focused = document.hasFocus();
    const isCurrent = () => {
      if (
        !active ||
        !element.isConnected ||
        element.dataset.terminalDropLeaf !== String(leaf) ||
        element.closest('[hidden], [inert], [data-pane-hidden="true"]') ||
        pending.get(id) !== queue ||
        queue.input !== document.activeElement ||
        (focused && !document.hasFocus()) ||
        ghosttyPtyIdForLeaf(leaf) !== id ||
        ghosttyDropTarget(leaf) !== insertWhenReady
      )
        return false;
      const next = options.focus?.(leaf);
      const env = options.workspace?.();
      // A paste can focus its split and its card in either order.
      const ownFocus = queue.focusedLeaf === leaf;
      return (
        focus?.spaceId === next?.spaceId &&
        focus?.tabId === next?.tabId &&
        (focus?.activeTabId === next?.activeTabId ||
          (ownFocus && next?.activeTabId === next?.tabId)) &&
        (focus?.activeLeafId === next?.activeLeafId ||
          (ownFocus && next?.activeLeafId === leaf)) &&
        workspace?.kind === env?.kind &&
        (workspace?.kind !== "wsl" ||
          (env?.kind === "wsl" && workspace.distro === env.distro))
      );
    };
    queue.jobs.push({
      current: isCurrent,
      deliver(dialect) {
        const paste = (values: string[]) => {
          if (!isCurrent() || !validPaths(values)) return;
          return insertWhenReady(() => {
            if (!isCurrent()) return;
            pasting = queue;
            try {
              const pasted = pasteIntoGhosttySession(
                leaf,
                formatDroppedPaths(values, dialect),
              );
              if (pasted && element.contains(document.activeElement)) {
                queue.input = document.activeElement;
                queue.focusedLeaf = leaf;
              }
            } finally {
              pasting = undefined;
            }
          });
        };
        if (!plan || workspace?.kind !== "wsl")
          return files instanceof Promise ? files.then(paste) : paste(files);
        if (!plan.drives.length) return paste(plan.paths([]));
        if (!focus) throw new Error("Choose an active WSL terminal.");
        return commands
          .terminalDriveRoots(
            focus.tabId,
            leaf,
            id,
            workspace.distro,
            plan.drives,
          )
          .then((roots) => paste(plan.paths(roots)));
      },
    });
    if (queue.jobs.length === 1) void deliver(id, queue);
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
