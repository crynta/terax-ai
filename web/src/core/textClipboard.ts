import { isTauri } from "@tauri-apps/api/core";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";

const COPY_TIMEOUT_MS = 3000;

// All native text copies in this webview compete for the same clipboard.
export let pendingNativeWrite: Promise<string> | null = null;

// A stalled selection or path lookup must not block unrelated copies.
async function resolveClipboardText(source: Promise<string>): Promise<string> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<null>((resolve) => {
    timer = setTimeout(resolve, COPY_TIMEOUT_MS, null);
  });
  try {
    const text = await Promise.race([source, deadline]);
    if (!text) throw new Error("Clipboard text is unavailable");
    return text;
  } finally {
    clearTimeout(timer);
  }
}

type CopyOptions = {
  isCurrent?: () => boolean;
  // A rich copy writes both HTML and text, but the terminal needs only the text.
  write?: (text: string) => Promise<void>;
};

/** Keep main-window clipboard writes in the order the user requested them. */
export async function writeClipboardText(
  source: string | Promise<string>,
  options?: CopyOptions,
): Promise<void> {
  const native = isTauri();
  const text =
    typeof source === "string" ? source : resolveClipboardText(source);
  const write = async (previous: Promise<string> | null) => {
    let value: string;
    if (!previous && typeof text === "string") {
      // Invoke the browser clipboard while the user gesture is still active.
      value = text;
    } else {
      // Observe a failed lookup immediately, but never overtake an older copy.
      const [, result] = await Promise.allSettled([previous, text]);
      if (result.status === "rejected") throw result.reason;
      value = result.value;
    }
    if (options?.isCurrent && !options.isCurrent())
      throw new Error("Copy source is no longer available");
    if (options?.write) await options.write(value);
    else if (native) await writeText(value);
    else {
      if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
      await navigator.clipboard.writeText(value);
    }
    return value;
  };
  if (!native) {
    await write(null);
    return;
  }
  const pending = write(pendingNativeWrite);
  pendingNativeWrite = pending;
  try {
    await pending;
  } finally {
    if (pendingNativeWrite === pending) pendingNativeWrite = null;
  }
}
