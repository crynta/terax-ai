let focusRequest: { leafId: number } | undefined;

export function releaseTerminalFocus(leafId: number): void {
  if (focusRequest?.leafId === leafId) focusRequest = undefined;
}

export function beginTerminalFocus(leafId: number): () => boolean {
  const request = { leafId };
  focusRequest = request;
  const active = document.activeElement;
  if (
    active instanceof HTMLElement &&
    active.matches(
      "[data-terax-ghostty-surface] > textarea, [data-shell-prompt] [contenteditable=true]",
    ) &&
    !canRestoreTerminalFocus(leafId)
  )
    active.blur();
  return () => request === focusRequest;
}

export function canRestoreTerminalFocus(
  leafId: number,
  launcher: Element | null = null,
): boolean {
  if (focusRequest && focusRequest.leafId !== leafId) return false;
  const active = document.activeElement;
  const pane = `[data-pane-leaf="${leafId}"]`;
  return (
    !active ||
    active === launcher ||
    active === document.body ||
    active.matches(
      `${pane}, ${pane} [data-terax-ghostty-surface] > textarea`,
    ) ||
    !!active.closest(`[data-shell-prompt="${leafId}"]`)
  );
}
