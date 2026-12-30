import type { Theme, ThemeMode } from "@/features/theme/types";
import { createRoot, createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import {
  createTerminalSettings,
  createTerminalVisualSettings,
} from "../terminalSettings";

const mocks = vi.hoisted(() => ({
  useTopic: vi.fn(),
  useTheme: vi.fn(),
  subscribeSymbolFonts: vi.fn(),
  symbolFontEpoch: vi.fn(),
}));

vi.mock("@/core/state", () => ({ useTopic: mocks.useTopic }));
vi.mock("@/features/theme/ThemeProvider", () => ({
  useTheme: mocks.useTheme,
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@/core/fonts", () => ({
  resolveFontFamily: (name: string) => name || "Detected Mono",
  subscribeSymbolFonts: mocks.subscribeSymbolFonts,
  symbolFontEpoch: mocks.symbolFontEpoch,
}));

it("applies terminal preferences, zoom, theme font variants and symbol font updates", () => {
  const [payload, setPayload] = createSignal<Record<string, unknown>>();
  const [mode, setMode] = createSignal<ThemeMode>("dark");
  const activeTheme: Theme = {
    id: "test",
    name: "Test",
    variants: {
      light: {
        colors: {},
        terminal: { fontFamily: "Theme Mono", fontSize: 20 },
      },
      dark: { colors: {} },
    },
  };
  mocks.useTopic.mockReturnValue({
    get value() {
      return payload();
    },
  });
  mocks.useTheme.mockReturnValue({
    activeTheme,
    get resolvedMode() {
      return mode();
    },
  });
  const unsubscribe = vi.fn();
  let refreshSymbols!: () => void;
  mocks.subscribeSymbolFonts.mockImplementation((refresh) => {
    refreshSymbols = refresh;
    return unsubscribe;
  });
  mocks.symbolFontEpoch.mockReturnValue(0);

  const view = createRoot((dispose) => ({
    dispose,
    settings: createTerminalSettings(),
    ...createTerminalVisualSettings(),
  }));
  try {
    flush();
    expect(view.settings()).toMatchObject({
      terminalRenderer: "auto",
      terminalCursorStyle: "bar",
      terminalScreenReader: false,
    });
    expect(view.font()).toMatchObject({
      family: "Detected Mono",
      size: 14,
      lineHeight: 1.2,
      symbols: 0,
    });

    const firstTheme = view.themeRevision();
    setPayload({
      terminalCursorStyle: "underline",
      terminalCursorBlink: true,
      terminalScreenReader: true,
      terminalFontFamily: "Configured Mono",
      terminalFontSize: 16,
      terminalFontWeight: "bold",
      terminalLetterSpacing: -1,
      terminalLineHeight: 1.5,
      zoomLevel: 1.25,
    });
    flush();
    expect(view.settings()).toMatchObject({
      terminalCursorStyle: "underline",
      terminalCursorBlink: true,
      terminalScreenReader: true,
    });
    expect(view.font()).toMatchObject({
      family: "Configured Mono",
      size: 20,
      lineHeight: 1.5,
      letterSpacing: -1,
      weight: "bold",
    });
    expect(view.themeRevision()).toBe(firstTheme);

    setMode("light");
    flush();
    expect(view.themeRevision()).not.toBe(firstTheme);
    expect(view.font()).toMatchObject({ family: "Theme Mono", size: 25 });

    mocks.symbolFontEpoch.mockReturnValue(1);
    refreshSymbols();
    flush();
    expect(view.font().symbols).toBe(1);
  } finally {
    view.dispose();
  }
  expect(unsubscribe).toHaveBeenCalledOnce();
});
