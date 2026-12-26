import type { EditorTheme, Settings_Serialize } from "@/core/bindings";
import { useTopic } from "@/core/state";
import { useTheme } from "@/features/theme";
import { EDITOR_THEME_EXT } from "@/core/editor/themes";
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

export function useEditorTheme(preference: () => EditorTheme | undefined) {
  const appearance = useTheme();
  return createMemo(() => {
    const mode = appearance.resolvedMode;
    const pair = appearance.activeTheme.editorTheme;
    const preferred = preference();
    const id =
      preferred && preferred !== "auto"
        ? preferred
        : (pair?.[mode] ?? pair?.dark ?? pair?.light);
    return id && Object.hasOwn(EDITOR_THEME_EXT, id)
      ? EDITOR_THEME_EXT[id as keyof typeof EDITOR_THEME_EXT]
      : EDITOR_THEME_EXT[mode === "dark" ? "atomone" : "github-light"];
  });
}

export function useEditorPreferences() {
  const settings = isTauri()
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;
  const theme = useEditorTheme(() => settings?.value?.editorTheme);

  return createMemo((): EditorPreferences => {
    const prefs = settings?.value;
    return {
      theme: theme(),
      fontSize: prefs?.editorFontSize ?? defaultEditorPreferences.fontSize,
      vimMode: prefs?.vimMode ?? defaultEditorPreferences.vimMode,
      wrapColumn: prefs?.editorWordWrap ? prefs.editorWordWrapColumn : null,
    };
  });
}
