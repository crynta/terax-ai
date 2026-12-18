import { describe, expect, it, vi } from "vitest";
import {
  isShortcutRecorderTarget,
  SHORTCUT_RECORDER_ATTR,
  shouldDeferSidebarToggle,
  shouldDisableAskSelection,
  shouldDisablePaneSwapShortcut,
} from "@/modules/shortcuts/lib/shortcutScope";

describe("shouldDisablePaneSwapShortcut", () => {
  it.each([
    "pane.swapLeft",
    "pane.swapRight",
    "pane.swapUp",
    "pane.swapDown",
  ] as const)("disables %s outside multi-pane terminals", (id) => {
    expect(shouldDisablePaneSwapShortcut(id, null)).toBe(true);
    expect(shouldDisablePaneSwapShortcut(id, 1)).toBe(true);
    expect(shouldDisablePaneSwapShortcut(id, 2)).toBe(false);
  });

  it("rejects unrelated shortcuts", () => {
    expect(shouldDisablePaneSwapShortcut("pane.focusNext", null)).toBe(false);
    expect(shouldDisablePaneSwapShortcut("editor.undo", 1)).toBe(false);
  });
});

describe("shouldDisableAskSelection", () => {
  const plain = { ctrlKey: true, shiftKey: false };
  const chord = { ctrlKey: true, shiftKey: true };

  it("always runs on Ctrl+Shift, selection or not, terminal or not", () => {
    for (const inTerminal of [true, false])
      for (const selected of [true, false])
        expect(
          shouldDisableAskSelection(
            chord,
            () => inTerminal,
            () => selected,
          ),
        ).toBe(false);
  });

  it("leaves a user's plain Ctrl+J to the shell when nothing is selected", () => {
    expect(
      shouldDisableAskSelection(
        plain,
        () => true,
        () => false,
      ),
    ).toBe(true);
    expect(
      shouldDisableAskSelection(
        plain,
        () => true,
        () => true,
      ),
    ).toBe(false);
    expect(
      shouldDisableAskSelection(
        plain,
        () => false,
        () => false,
      ),
    ).toBe(false);
  });

  it("does not read the selection when the chord already decides", () => {
    const selected = vi.fn(() => false);
    shouldDisableAskSelection(chord, () => true, selected);
    expect(selected).not.toHaveBeenCalled();
  });
});

describe("shouldDeferSidebarToggle", () => {
  const key = (ctrlKey: boolean, metaKey: boolean, shiftKey: boolean) => ({
    ctrlKey,
    metaKey,
    shiftKey,
  });

  it("leaves plain Ctrl+B to a focused terminal", () => {
    expect(shouldDeferSidebarToggle(key(true, false, false), () => true)).toBe(
      true,
    );
    expect(shouldDeferSidebarToggle(key(true, false, false), () => false)).toBe(
      false,
    );
  });

  it("keeps Cmd+B, Cmd+Shift+B and Ctrl+Shift+B in a terminal", () => {
    for (const event of [
      key(false, true, false),
      key(false, true, true),
      key(true, false, true),
    ])
      expect(shouldDeferSidebarToggle(event, () => true)).toBe(false);
  });
});

describe("isShortcutRecorderTarget", () => {
  it("matches an element inside a recording shortcut button", () => {
    const target = {
      closest: (selector: string) =>
        selector === `[${SHORTCUT_RECORDER_ATTR}]` ? {} : null,
    };
    expect(isShortcutRecorderTarget(target as unknown as EventTarget)).toBe(
      true,
    );
  });

  it("ignores other targets", () => {
    const target = { closest: () => null };
    expect(isShortcutRecorderTarget(target as unknown as EventTarget)).toBe(
      false,
    );
    expect(isShortcutRecorderTarget(null)).toBe(false);
    expect(isShortcutRecorderTarget({} as EventTarget)).toBe(false);
  });
});
