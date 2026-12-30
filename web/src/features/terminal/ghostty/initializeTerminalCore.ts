import type { TerminalCoreKind } from "@/features/terminal/backend/selection";

const NATIVE_INIT_FAILURE = "native terminal initialization failed:";

export class NativeTerminalInitializationError extends Error {
  constructor(error: unknown) {
    super(error instanceof Error ? error.message : String(error));
  }

  static fromPtyOpen(error: unknown): NativeTerminalInitializationError | null {
    const message = error instanceof Error ? error.message : error;
    return typeof message === "string" &&
      message.startsWith(NATIVE_INIT_FAILURE)
      ? new NativeTerminalInitializationError(message)
      : null;
  }
}

export function hasRetainedTerminal(error: unknown): boolean {
  const message = error instanceof Error ? error.message : error;
  return message === "This pane still has a native terminal";
}

export async function initializeTerminalCore(
  preferred: TerminalCoreKind,
  initialize: (kind: TerminalCoreKind) => Promise<void>,
  isCurrent: () => boolean,
  onFallback: (reason: NativeTerminalInitializationError | "retained") => void,
): Promise<void> {
  try {
    await initialize(preferred);
  } catch (error) {
    // A native PTY owns its model. Only its original core can resume it.
    if (preferred === "adapted" && hasRetainedTerminal(error)) {
      if (!isCurrent()) return;
      onFallback("retained");
      try {
        await initialize("native");
      } catch (failure) {
        if (failure instanceof NativeTerminalInitializationError) throw error;
        throw failure;
      }
      return;
    }
    if (
      preferred !== "native" ||
      !(error instanceof NativeTerminalInitializationError)
    )
      throw error;
    if (!isCurrent()) return;
    onFallback(error);
    await initialize("adapted");
  }
}
