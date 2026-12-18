// A renderer or shell prompt can become ready after the user has started
// typing elsewhere. Explicit requests to focus the terminal skip this check.
export function canRestoreTerminalFocus(leafId: number): boolean {
  const active = document.activeElement;
  return (
    !active ||
    active === document.body ||
    !!active.closest(
      `[data-pane-leaf="${leafId}"],[data-shell-prompt="${leafId}"]`,
    )
  );
}
