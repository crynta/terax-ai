import type { SettingsTab } from "./openSettingsWindow";

export const SETTINGS_SECTIONS: readonly SettingsTab[] = [
  "general",
  "editor",
  "themes",
  "shortcuts",
  "models",
  "agents",
  "fork",
  "about",
];

/** Maps a requested section (deep link, event payload) to a known one; the
 *  legacy "ai" and "connections" ids moved to "models". */
export function parseSettingsSection(
  raw: string | null | undefined,
): SettingsTab | null {
  if (raw === "ai" || raw === "connections") return "models";
  return raw && (SETTINGS_SECTIONS as readonly string[]).includes(raw)
    ? (raw as SettingsTab)
    : null;
}

type Opener = (section?: SettingsTab) => void;

let opener: Opener | null = null;

/** The main window registers how Settings opens (a tab); modules outside the
 *  tab owner call `openSettings` without depending on it. */
export function registerSettingsOpener(fn: Opener): () => void {
  opener = fn;
  return () => {
    if (opener === fn) opener = null;
  };
}

export function openSettings(section?: SettingsTab): void {
  opener?.(section);
}
