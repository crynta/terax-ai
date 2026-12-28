import { pendingNativeWrite } from "@/core/textClipboard";
import { isTauri } from "@tauri-apps/api/core";
import { readText } from "@tauri-apps/plugin-clipboard-manager";

export { writeClipboardText as writeTerminalClipboard } from "@/core/textClipboard";

export type PasteSnapshot = string | Promise<string | null>;

// Menu events can carry stale or empty text until a native copy finishes.
export function terminalPasteSnapshot(text?: string | null): PasteSnapshot {
  return pendingNativeWrite ? readTerminalClipboard() : (text ?? "");
}

export async function readTerminalClipboard(): Promise<string | null> {
  if (pendingNativeWrite) {
    try {
      // A later copy can win a second trip to the system clipboard.
      return await pendingNativeWrite;
    } catch {
      return null;
    }
  }
  try {
    if (isTauri()) return await readText();
    return (await navigator.clipboard?.readText()) ?? "";
  } catch {
    return "";
  }
}

export function hasPendingTerminalCopy(): boolean {
  return pendingNativeWrite !== null;
}
