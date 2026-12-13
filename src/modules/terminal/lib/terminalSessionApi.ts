import type { BlockMode } from "@/modules/terminal/block/lib/modeMachine";
import {
  clearGhosttySession,
  disposeGhosttySession,
  focusGhosttySession,
  ghosttyFocusedLeaf,
  ghosttyLeafHasForegroundProcess,
  ghosttyLeafIdForPty,
  ghosttyCwdForLeaf,
  ghosttyProgramScroll,
  ghosttyPtyIdForLeaf,
  ghosttyRevisionForLeaf,
  ghosttyScreenForLeaf,
  ghosttySelectionForLeaf,
  ghosttyStyledScreenForLeaf,
  hasGhosttySession,
  interruptGhosttySession,
  pasteIntoGhosttySession,
  ghosttyBracketedPaste,
  scrollGhosttyProgram,
  submitToGhosttySession,
  whenGhosttySessionReady,
  writeToGhosttySession,
} from "@/modules/terminal/ghostty/useGhosttyTerminalSession";
import {
  disposeGhosttyBlocks,
  ensureGhosttyBlocks,
  ghosttyBlocks,
} from "@/modules/terminal/ghostty/ghosttyBlockSessions";
export type { WatermarkState } from "@/modules/terminal/ghostty/ghosttyBlockSessions";
import { encodeTerminalPasteInput } from "@/modules/terminal/ghostty/input/terminalInputEncoding";
import { forgetLeafPresentation } from "@/modules/terminal/lib/ptyPresentation";
import type { WatermarkState } from "@/modules/terminal/ghostty/ghosttyBlockSessions";

export async function whenSessionReady(
  leafId: number,
  timeoutMs = 4_000,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const remaining = Math.max(0, deadline - Date.now());
    if (hasGhosttySession(leafId)) {
      await withTimeout(whenGhosttySessionReady(leafId), remaining);
      return;
    }
    await delay(Math.min(10, remaining));
  }
}

export function writeToSession(leafId: number, data: string): boolean {
  return writeToGhosttySession(leafId, data);
}

/** False when the terminal did not take the text (shell gone, or its input queue full). */
export function submitToLeaf(leafId: number, text: string): boolean {
  return submitToGhosttySession(leafId, text);
}

export function interruptLeaf(leafId: number): void {
  interruptGhosttySession(leafId);
}

/**
 * Pastes text and, when asked, its Enter as one write the input queue takes
 * whole or not at all. A paste without Enter at a block prompt goes to its
 * command editor, as a local paste would.
 */
export function pasteToLeaf(
  leafId: number,
  text: string,
  enter: boolean,
): boolean {
  if (!enter && getLeafBlockMode(leafId) === "prompt") {
    return pasteIntoGhosttySession(leafId, text);
  }
  return writeToGhosttySession(
    leafId,
    encodeTerminalPasteInput(text, ghosttyBracketedPaste(leafId), enter),
  );
}

export function pasteIntoSession(leafId: number, text: string): boolean {
  return pasteIntoGhosttySession(leafId, text);
}

export function leafScreen(
  leafId: number,
  maxLines: number,
): { text: string; cols: number } | null {
  return ghosttyScreenForLeaf(leafId, maxLines);
}

/**
 * Whether the leaf's program scrolls itself (a full-screen program on the
 * alternate screen): "report" takes wheel notches, "arrows" lines.
 */
export function leafProgramScroll(leafId: number): "report" | "arrows" | null {
  return ghosttyProgramScroll(leafId);
}

/** Wheel steps for that program; positive scrolls toward newer output. */
export function scrollLeafProgram(leafId: number, steps: number): boolean {
  return scrollGhosttyProgram(leafId, steps);
}

/** A number that changes whenever the leaf's terminal content does. */
export function leafRevision(leafId: number): number | null {
  return ghosttyRevisionForLeaf(leafId);
}

/** The last lines with the visible ones in their real colours (see the model). */
export function leafStyledScreen(
  leafId: number,
  maxLines: number,
): ReturnType<typeof ghosttyStyledScreenForLeaf> {
  return ghosttyStyledScreenForLeaf(leafId, maxLines);
}

export function leafCwd(leafId: number): string | null {
  return ghosttyCwdForLeaf(leafId);
}

export function navigateFocusedBlocks(direction: -1 | 1): boolean {
  const leaf = ghosttyFocusedLeaf();
  return (
    leaf !== null &&
    (ghosttyBlocks(leaf)?.controller?.navigate(direction) ?? false)
  );
}

export function clearLeafBlockSelection(leafId: number): boolean {
  return ghosttyBlocks(leafId)?.controller?.clearSelection() ?? false;
}

export function leafGridSelection(leafId: number): string | null {
  return ghosttySelectionForLeaf(leafId);
}

export function getLeafBlockMode(leafId: number): BlockMode {
  return ghosttyBlocks(leafId)?.getMode() ?? "plain";
}

export function subscribeLeafBlockMode(
  leafId: number,
  callback: () => void,
): () => void {
  return ensureGhosttyBlocks(leafId).subscribeMode(callback);
}

export function setLeafInputFocus(
  leafId: number,
  callback: (() => void) | null,
): void {
  const state = callback ? ensureGhosttyBlocks(leafId) : ghosttyBlocks(leafId);
  if (state) state.focus = callback;
}

export function setLeafInputPaste(
  leafId: number,
  paste: ((text: string) => void) | null,
): void {
  const state = paste ? ensureGhosttyBlocks(leafId) : ghosttyBlocks(leafId);
  if (state) state.paste = paste;
}

export function setLeafInputKeyDown(
  leafId: number,
  handler: ((event: KeyboardEvent) => boolean) | null,
): void {
  const state = handler ? ensureGhosttyBlocks(leafId) : ghosttyBlocks(leafId);
  if (state) state.keyDown = handler;
}

export function focusLeafInput(leafId: number): void {
  const state = ghosttyBlocks(leafId);
  if (state?.getMode() === "prompt" && state.focus) state.focus();
  else focusGhosttySession(leafId);
}

export function getLeafDraft(leafId: number): string {
  return ghosttyBlocks(leafId)?.draft ?? "";
}

export function setLeafDraft(leafId: number, text: string): void {
  const state = ghosttyBlocks(leafId);
  if (state) state.draft = text;
}

export function setLeafInputActivity(leafId: number, active: boolean): void {
  const blocks = ghosttyBlocks(leafId);
  if (!blocks || blocks.inputActive === active) return;
  blocks.inputActive = active;
  blocks.changed();
}

export function blockWatermarkState(leafId: number): WatermarkState {
  return ghosttyBlocks(leafId)?.watermark() ?? "hidden";
}

export function clearFocusedTerminal(): boolean {
  const ghosttyLeaf = ghosttyFocusedLeaf();
  if (ghosttyLeaf !== null) return clearGhosttySession(ghosttyLeaf);
  return false;
}

export function leafIdForPty(ptyId: number): number | null {
  return ghosttyLeafIdForPty(ptyId);
}

export function ptyIdForLeaf(leafId: number): number | null {
  return ghosttyPtyIdForLeaf(leafId);
}

export async function leafHasForegroundProcess(
  leafId: number,
): Promise<boolean> {
  return ghosttyLeafHasForegroundProcess(leafId);
}

export function disposeSession(leafId: number): void {
  disposeGhosttySession(leafId);
  disposeGhosttyBlocks(leafId);
  forgetLeafPresentation(leafId);
}

function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

async function withTimeout(
  promise: Promise<unknown>,
  timeoutMs: number,
): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      promise,
      new Promise<void>((resolve) => {
        timer = setTimeout(resolve, timeoutMs);
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}
