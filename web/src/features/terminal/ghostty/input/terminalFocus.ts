let focusRequest: { leafId: number } | undefined;

export function pendingTerminalFocus(
  leafId: number,
  launcher: Element | null = null,
) {
  const previous = focusRequest;
  return () =>
    (previous === focusRequest || focusRequest?.leafId === leafId) &&
    (document.activeElement === launcher || canRestoreTerminalFocus(leafId));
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

export function canRestoreTerminalFocus(leafId: number): boolean {
  const active = document.activeElement;
  const pane = `[data-pane-leaf="${leafId}"]`;
  return (
    !active ||
    active === document.body ||
    active.matches(
      `${pane}, ${pane} [data-terax-ghostty-surface] > textarea`,
    ) ||
    !!active.closest(`[data-shell-prompt="${leafId}"]`)
  );
}
