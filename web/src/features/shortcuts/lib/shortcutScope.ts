import { IS_MAC } from "@/core/platform";
import { matchBinding, type ShortcutId } from "../shortcutCatalog";

export function inFindBar(event: KeyboardEvent): boolean {
  return (
    event.target instanceof Element && !!event.target.closest("[data-find-bar]")
  );
}

// Leave Ctrl+F with readline, block prompts and Vim. It can still refocus
// the query once the terminal's own search bar has focus.
export function isPaneFind(
  event: KeyboardEvent,
  allowed?: () => boolean,
): boolean {
  return (
    !IS_MAC &&
    event.ctrlKey &&
    !event.repeat &&
    matchBinding(event, { ctrl: true, key: "f" }) &&
    (allowed?.() || inFindBar(event)) &&
    !(event.target instanceof Element && event.target.closest(".cm-vimMode"))
  );
}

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
