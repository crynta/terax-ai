import type { ShortcutId } from "@/modules/shortcuts/shortcuts";

function isPaneSwapShortcut(id: ShortcutId): boolean {
  return (
    id === "pane.swapLeft" ||
    id === "pane.swapRight" ||
    id === "pane.swapUp" ||
    id === "pane.swapDown"
  );
}

export function shouldDisablePaneSwapShortcut(
  id: ShortcutId,
  terminalPaneCount: number | null,
): boolean {
  return (
    isPaneSwapShortcut(id) &&
    (terminalPaneCount === null || terminalPaneCount < 2)
  );
}

/**
 * Ask AI in a terminal with nothing selected would swallow its key. A
 * Ctrl+Shift chord is the app's alone (outside the Kitty protocol it reaches
 * the shell as a control byte nothing reads), so only other bindings, such as a
 * user's plain Ctrl+J (a newline), are left to the shell.
 */
export function shouldDisableAskSelection(
  event: Pick<KeyboardEvent, "ctrlKey" | "shiftKey">,
  inTerminal: () => boolean,
  hasSelection: () => boolean,
): boolean {
  if (event.ctrlKey && event.shiftKey) return false;
  return inTerminal() && !hasSelection();
}

/**
 * Plain Ctrl+B is Claude Code's "run in background" key, so a terminal keeps it
 * when a user binds the sidebar there. Any chord with Shift or Command never
 * reaches the shell (macOS sends no Command keys to a PTY), so it stays ours.
 */
export function shouldDeferSidebarToggle(
  event: Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "shiftKey">,
  inTerminal: () => boolean,
): boolean {
  if (!event.ctrlKey || event.metaKey || event.shiftKey) return false;
  return inTerminal();
}

/** Marks the Settings key recorder while it listens, so app shortcuts do not
 *  fire on the combination being recorded (Settings can be a main-window tab). */
export const SHORTCUT_RECORDER_ATTR = "data-shortcut-recording";

export function isShortcutRecorderTarget(target: EventTarget | null): boolean {
  const el = target as { closest?: (selector: string) => unknown } | null;
  return Boolean(el?.closest?.(`[${SHORTCUT_RECORDER_ATTR}]`));
}
