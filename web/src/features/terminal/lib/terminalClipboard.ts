import {
  pendingNativeWrite,
  resolveClipboardText,
  writeNativeClipboardText,
} from "@/core/textClipboard";
import { isTauri } from "@tauri-apps/api/core";

type CopySource = string | Promise<string>;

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
    if (isTauri()) {
      const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
      return await readText();
    }
    return (await navigator.clipboard?.readText()) ?? "";
  } catch {
    return "";
  }
}

export async function writeTerminalClipboard(source: CopySource): Promise<void> {
  if (isTauri()) return writeNativeClipboardText(source);
  const text =
    typeof source === "string" ? source : await resolveClipboardText(source);
  if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
  await navigator.clipboard.writeText(text);
}
