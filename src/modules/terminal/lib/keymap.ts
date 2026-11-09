export type TerminalKeyEvent = Pick<
  KeyboardEvent,
  "altKey" | "ctrlKey" | "metaKey" | "shiftKey" | "key" | "code"
>;

export type PlatformOpts = { isMac: boolean };

export function terminalWordNavigationSequence(
  event: TerminalKeyEvent,
): string | null {
  if (!event.altKey || event.ctrlKey || event.metaKey) return null;
  if (event.key === "ArrowLeft" || event.code === "ArrowLeft") return "\x1bb";
  if (event.key === "ArrowRight" || event.code === "ArrowRight") return "\x1bf";
  return null;
}

/** Cmd+Left/Right → readline line-start (Ctrl+A) / line-end (Ctrl+E).
 * macOS-only — Cmd doesn't exist as a navigation modifier elsewhere. */
export function terminalLineNavigationSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (!opts.isMac) return null;
  if (!event.metaKey || event.altKey || event.ctrlKey) return null;
  if (event.key === "ArrowLeft" || event.code === "ArrowLeft") return "\x01";
  if (event.key === "ArrowRight" || event.code === "ArrowRight") return "\x05";
  return null;
}

/** Modifier+Backspace deletion:
 *   macOS  Cmd+Backspace    → Ctrl+U (kill-to-line-start)
 *   macOS  Option+Backspace → Ctrl+W (kill-word-backward)
 *   Other  Ctrl+Backspace   → Ctrl+W (kill-word-backward), unless the
 *          application enabled the Kitty protocol: it gets `CSI 127;5u`
 */
export function terminalDeleteSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts & { kittyFlags?: () => number },
): string | null {
  if (event.key !== "Backspace" && event.code !== "Backspace") return null;
  if (opts.isMac) {
    if (event.metaKey && !event.altKey && !event.ctrlKey) return "\x15";
    if (event.altKey && !event.metaKey && !event.ctrlKey) return "\x17";
    return null;
  }
  if (event.ctrlKey && !event.altKey && !event.metaKey)
    return opts.kittyFlags?.() ? null : "\x17";
  return null;
}

/** Cmd+Z → readline undo (Ctrl+_). Cmd+Shift+Z (redo) has no readline equivalent. */
export function terminalUndoSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (!opts.isMac) return null;
  if (!event.metaKey || event.altKey || event.ctrlKey || event.shiftKey)
    return null;
  if (event.code === "KeyZ" || event.key.toLowerCase() === "z") return "\x1f";
  return null;
}

/** Forward deletion (Fn+Delete):
 *   Option+Fn+Delete → Esc d (kill-word-forward)
 *   macOS Cmd+Fn+Delete → Ctrl+K (kill-to-line-end)
 */
export function terminalForwardDeleteSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (event.key !== "Delete") return null;
  if (event.ctrlKey || event.shiftKey) return null;
  if (event.altKey && !event.metaKey) return "\x1bd";
  if (opts.isMac && event.metaKey && !event.altKey) return "\x0b";
  return null;
}

/**
 * Command-key editing (line start/end, kill line) has no terminal encoding, so
 * it is the same readline control character on either screen. Option and Ctrl
 * word motion is a real key on the alternate screen (`CSI 1;3D`): a full-screen
 * application gets the key, not a shell binding.
 */
export function terminalReadlineSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts & {
    alternateScreen: () => boolean;
    kittyFlags?: () => number;
  },
): string | null {
  const command =
    terminalLineNavigationSequence(event, opts) ??
    (event.metaKey
      ? (terminalDeleteSequence(event, opts) ??
        terminalUndoSequence(event, opts) ??
        terminalForwardDeleteSequence(event, opts))
      : null);
  if (command || opts.alternateScreen()) return command;
  return (
    terminalWordNavigationSequence(event) ??
    terminalDeleteSequence(event, opts) ??
    terminalForwardDeleteSequence(event, opts)
  );
}
