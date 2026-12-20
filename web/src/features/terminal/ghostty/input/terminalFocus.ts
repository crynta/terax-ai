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
