import { commands } from "@/core/commands";
import { emit } from "@tauri-apps/api/event";
import { appConfigDir, join } from "@tauri-apps/api/path";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  THEME_EDIT_EVENT,
  type ThemeEditRequest,
} from "@/core/themeEditRequest";

export async function handOffThemeEdit(request: ThemeEditRequest) {
  await emit(THEME_EDIT_EVENT, request);
  await getCurrentWindow().close();
}

export async function removeThemeFile(id: string) {
  // IDs come from validated custom themes and cannot contain path separators.
  try {
    const dir = await join(await appConfigDir(), "themes");
    if ((await commands.fsStat(dir, null, null)).kind !== "dir") return;
    const path = await join(dir, `${id}.terax-theme`);
    if ((await commands.fsStat(path, null, null)).kind !== "file") return;
    await commands.fsDelete(path, null);
  } catch {
    // Imported themes may never have been opened as files.
  }
}
