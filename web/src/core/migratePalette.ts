import { commands } from "@/core/commands";

const keys = {
  mru: "terax-palette-mru",
  recentFiles: "terax-palette-recent-files",
  lastCheck: "terax:updater:last-check",
} as const;

// The main window owns the handoff. A failed native save leaves the source
// intact, and a reload after a successful save can finish removing the keys.
export async function migratePalette(storage = window.localStorage) {
  const input = {
    mru: storage.getItem(keys.mru),
    recentFiles: storage.getItem(keys.recentFiles),
    lastCheck: storage.getItem(keys.lastCheck),
  };
  await commands.paletteMigrateLegacy(input);
  for (const field of Object.keys(keys) as (keyof typeof keys)[]) {
    if (
      input[field] !== null &&
      storage.getItem(keys[field]) === input[field]
    ) {
      storage.removeItem(keys[field]);
    }
  }
}
