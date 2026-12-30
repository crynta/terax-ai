import type { TerminalCoreKind } from "@/features/terminal/backend/selection";

const RECONNECT =
  "Retry to reconnect to the running terminal, or close the pane to stop it. If this is your only tab, open another one first.";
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

function hasRetainedTerminal(error: unknown): boolean {
  const message = error instanceof Error ? error.message : error;
  return message === "This pane still has a native terminal";
}

export async function initializeTerminalCore(
  preferred: TerminalCoreKind | "retained",
  initialize: (kind: TerminalCoreKind) => Promise<void>,
  isCurrent: () => boolean,
  onFallback: (reason: NativeTerminalInitializationError | "retained") => void,
): Promise<void> {
  async function openAdapted() {
    try {
      return await initialize("adapted");
    } catch (error) {
      if (!hasRetainedTerminal(error)) throw error;
      if (!isCurrent()) return;
      onFallback("retained");
      return "retained";
    }
  }

  if (preferred === "adapted" && (await openAdapted()) !== "retained") return;

  try {
    return await initialize("native");
  } catch (error) {
    if (!(error instanceof NativeTerminalInitializationError)) throw error;
    if (!isCurrent()) return;
    // We just saw a live shell. Only a fresh PTY open can tell us it exited.
    if (
      preferred === "adapted" &&
      !error.message.startsWith(NATIVE_INIT_FAILURE)
    )
      throw new Error(RECONNECT);
    onFallback(error);
  }

  // The process may have exited while the user was deciding whether to retry.
  if ((await openAdapted()) === "retained") throw new Error(RECONNECT);
}
