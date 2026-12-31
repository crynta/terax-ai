import type { Settings_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { useTheme } from "@/features/theme";
import {
  resolveFontFamily,
  subscribeSymbolFonts,
  symbolFontEpoch,
} from "@/core/fonts";
import {
  fontSpecKey,
  type TerminalFontSpec,
} from "@/features/terminal/ghostty/gpu/terminalVisuals";
import { DEFAULT_MAC_OPTION_AS_ALT } from "@/features/terminal/ghostty/input/macOptionAsAlt";
import { DEFAULT_SCROLL_SPEED } from "@/features/terminal/ghostty/input/terminalWheel";
import { resolveTerminalFont } from "@/features/theme";
import { getDefaultTheme } from "@/features/theme/themes";
import { terminalGlassAlpha } from "@/features/theme/terminalGlass";
import { IS_MAC } from "@/core/platform";
import type { Theme, ThemeMode } from "@/features/theme";
import { isTauri } from "@tauri-apps/api/core";
import { createMemo, createSignal, onSettled } from "solid-js";

function terminalPreferences(settings?: Settings_Serialize) {
  return {
    terminalRenderer: settings?.terminalRenderer ?? "auto",
    terminalShell: settings?.terminalShell ?? "",
    terminalScrollback: settings?.terminalScrollback ?? 2000,
    terminalCursorStyle: settings?.terminalCursorStyle ?? "bar",
    terminalCursorBlink: settings?.terminalCursorBlink ?? false,
    terminalScrollSpeed: settings?.terminalScrollSpeed ?? DEFAULT_SCROLL_SPEED,
    terminalMacOptionAsAlt:
      settings?.terminalMacOptionAsAlt ?? DEFAULT_MAC_OPTION_AS_ALT,
    terminalScreenReader: settings?.terminalScreenReader ?? false,
  };
}

function terminalFont(
  settings: Settings_Serialize | undefined,
  theme: Theme,
  mode: ThemeMode,
  symbols: number,
  scaleWithZoom: boolean,
): TerminalFontSpec {
  const { fontFamily, fontSize, fontWeight } = resolveTerminalFont(
    {
      fontFamily: settings?.terminalFontFamily ?? "",
      fontSize: settings?.terminalFontSize ?? 14,
      fontWeight: settings?.terminalFontWeight ?? "normal",
    },
    theme,
    mode,
  );
  return {
    family: resolveFontFamily(fontFamily),
    size: scaleWithZoom
      ? Math.max(4, Math.round(fontSize * (settings?.zoomLevel ?? 1)))
      : fontSize,
    lineHeight: 1.2,
    letterSpacing: settings?.terminalLetterSpacing ?? 0,
    weight: fontWeight,
    symbols,
  };
}

export function createTerminalSettings() {
  const topic = isTauri()
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;
  return createMemo(() => terminalPreferences(topic?.value));
}

export function createTerminalVisualSettings(scaleWithZoom = true) {
  const topic = isTauri()
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;
  const theme = useTheme();
  const [symbols, setSymbols] = createSignal<number>(symbolFontEpoch);
  onSettled(() => {
    const unsubscribe = subscribeSymbolFonts(() =>
      setSymbols(symbolFontEpoch()),
    );
    setSymbols(symbolFontEpoch());
    return unsubscribe;
  });
  const themeRevision = createMemo(
    () =>
      [
        theme?.activeTheme ?? getDefaultTheme(),
        theme?.resolvedMode ?? "dark",
      ] as const,
  );
  const font = createMemo(
    () => {
      const [activeTheme, mode] = themeRevision();
      return terminalFont(
        topic?.value,
        activeTheme,
        mode,
        symbols(),
        scaleWithZoom,
      );
    },
    { equals: (previous, next) => fontSpecKey(previous) === fontSpecKey(next) },
  );
  const backgroundAlpha = createMemo(() =>
    terminalGlassAlpha(
      theme?.activeTheme,
      topic?.value?.windowVibrancy === true,
      IS_MAC,
    ),
  );
  return { font, themeRevision, backgroundAlpha };
}
