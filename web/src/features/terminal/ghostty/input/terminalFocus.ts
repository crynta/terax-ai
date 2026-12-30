export type FocusRequest = { leafId: number; cancel?: () => void };
let focusRequest: FocusRequest | undefined;

export function currentFocus(request: FocusRequest) {
  return request === focusRequest;
}

export function cancelTerminalRetry(leafId: number, release = false): void {
  if (focusRequest?.leafId === leafId) {
    focusRequest.cancel?.();
    focusRequest = release ? undefined : { leafId };
  }
}

export function beginTerminalFocus(leafId: number): FocusRequest {
  focusRequest?.cancel?.();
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
  return request;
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
