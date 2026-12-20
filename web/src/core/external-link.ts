import { openUrl } from "@tauri-apps/plugin-opener";

export function isExternalUrl(href: string): boolean {
  return /^(?:https?:|mailto:|tel:)/i.test(href);
}

export async function openExternalUrl(
  href: string,
  onSettled?: (opened: boolean) => void,
): Promise<void> {
  let opened = false;
  try {
    if (!isExternalUrl(href)) return;
    await openUrl(href);
    opened = true;
  } catch (error) {
    console.error("[terax] failed to open external link:", error);
  } finally {
    onSettled?.(opened);
  }
}
