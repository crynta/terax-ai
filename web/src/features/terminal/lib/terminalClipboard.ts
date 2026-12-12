import { isTauri } from "@tauri-apps/api/core";

const SELECTION_TIMEOUT_MS = 3000;
let pendingNativeWrite: Promise<string> | null = null;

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

// A stalled PTY must not block clipboard operations in every other pane.
async function readSelection(selection: Promise<string>): Promise<string> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<null>((resolve) => {
    timer = setTimeout(resolve, SELECTION_TIMEOUT_MS, null);
  });
  try {
    const text = await Promise.race([selection, deadline]);
    if (!text) throw new Error("Terminal selection is unavailable");
    return text;
  } finally {
    clearTimeout(timer);
  }
}

export async function writeTerminalClipboard(
  source: string | Promise<string>,
): Promise<void> {
  const text = typeof source === "string" ? source : readSelection(source);
  if (isTauri()) {
    const write = async (previous: Promise<string> | null) => {
      // Observe a failed selection immediately, but never overtake an older copy.
      const [, result] = await Promise.allSettled([previous, text]);
      if (result.status === "rejected") throw result.reason;
      const { writeText } = await import(
        "@tauri-apps/plugin-clipboard-manager"
      );
      await writeText(result.value);
      return result.value;
    };
    const pending = write(pendingNativeWrite);
    pendingNativeWrite = pending;
    try {
      await pending;
    } finally {
      if (pendingNativeWrite === pending) pendingNativeWrite = null;
    }
    return;
  }
  const value = typeof text === "string" ? text : await text;
  if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
  await navigator.clipboard.writeText(value);
}
