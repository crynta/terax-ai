import type { Settings_Serialize } from "@/core/bindings";
import { useTopic } from "@/core/state";
import { useTheme } from "@/features/theme/ThemeProvider";
import { EDITOR_THEME_EXT } from "@shared/modules/editor/lib/themes";
import { isTauri } from "@tauri-apps/api/core";
import type { Extension } from "@codemirror/state";
import { createMemo } from "solid-js";

export type EditorPreferences = {
  theme: Extension;
  fontSize: number;
  vimMode: boolean;
  wrapColumn: number | null;
};

export const defaultEditorPreferences: EditorPreferences = {
  theme: EDITOR_THEME_EXT.atomone,
  fontSize: 13,
  vimMode: false,
  wrapColumn: null,
};

export function useEditorPreferences() {
  const appearance = useTheme();
  const settings = isTauri()
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;

  return createMemo((): EditorPreferences => {
    const prefs = settings?.value;
    const mode = appearance.resolvedMode;
    const pair = appearance.activeTheme.editorTheme;
    const pairedTheme = pair?.[mode] ?? pair?.dark ?? pair?.light;
    const preferredTheme = prefs?.editorTheme;
    const themeId =
      preferredTheme && preferredTheme !== "auto"
        ? preferredTheme
        : pairedTheme;
    const fallback = mode === "dark" ? "atomone" : "github-light";

    return {
      theme:
        themeId && Object.hasOwn(EDITOR_THEME_EXT, themeId)
          ? EDITOR_THEME_EXT[themeId as keyof typeof EDITOR_THEME_EXT]
          : EDITOR_THEME_EXT[fallback],
      fontSize: prefs?.editorFontSize ?? defaultEditorPreferences.fontSize,
      vimMode: prefs?.vimMode ?? defaultEditorPreferences.vimMode,
      wrapColumn: prefs?.editorWordWrap ? prefs.editorWordWrapColumn : null,
    };
  });
}
