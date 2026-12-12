const COPY_TIMEOUT_MS = 3000;

// All native text copies in this webview compete for the same clipboard.
export let pendingNativeWrite: Promise<string> | null = null;

// A stalled selection or path lookup must not block unrelated copies.
export async function resolveClipboardText(
  source: Promise<string>,
): Promise<string> {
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

export async function writeNativeClipboardText(
  source: string | Promise<string>,
  isCurrent?: () => boolean,
): Promise<void> {
  const text =
    typeof source === "string" ? source : resolveClipboardText(source);
  const write = async (previous: Promise<string> | null) => {
    // Observe a failed lookup immediately, but never overtake an older copy.
    const [, result] = await Promise.allSettled([previous, text]);
    if (result.status === "rejected") throw result.reason;
    const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
    if (isCurrent && !isCurrent())
      throw new Error("Copy source is no longer available");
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
}
