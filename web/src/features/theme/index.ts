export { resolveTerminalFont } from "./resolveTerminalFont";
export { ThemeProvider, useTheme } from "./ThemeProvider";
export { DEFAULT_THEME_ID, type Theme, type ThemeMode } from "./types";
export { validateTheme } from "./validateTheme";
export { getWindowInactive, subscribeWindowInactive } from "./windowActivity";

export async function importBgImageFromFile(file: File) {
  const store = await import("./bgImageStore");
  return store.importBgImageFromFile(file);
}

export async function deleteBgImage(id: string) {
  const store = await import("./bgImageStore");
  return store.deleteBgImage(id);
}
