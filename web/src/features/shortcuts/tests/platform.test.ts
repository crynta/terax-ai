import { beforeEach, expect, it, vi } from "vitest";

const platform = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-os", () => ({ platform }));

beforeEach(() => {
  // The platform flags and the shortcut catalog are computed on first import.
  vi.resetModules();
  platform.mockReset();
});

it.each([
  ["macos", "meta", "⌘S"],
  ["windows", "ctrl", "Ctrl+S"],
  ["linux", "ctrl", "Ctrl+S"],
] as const)(
  "uses the %s modifier for shortcuts and pointer gestures",
  async (os, modifier, label) => {
    platform.mockReturnValue(os);
    const flags = await import("@/core/platform");
    const { getBindingTokens, SHORTCUTS } = await import("../shortcutCatalog");
    const save = SHORTCUTS.find((entry) => entry.id === "editor.save")
      ?.defaultBindings?.[0];

    expect(flags.IS_MAC).toBe(os === "macos");
    expect(flags.IS_WINDOWS).toBe(os === "windows");
    expect(flags.IS_LINUX).toBe(os === "linux");
    expect(flags.USE_CUSTOM_WINDOW_CONTROLS).toBe(os !== "macos");
    expect(flags.MOD_PROP).toBe(modifier);
    expect(getBindingTokens(save).join(flags.KEY_SEP)).toBe(label);
    const pressed = flags.isPrimaryModifierPressed;
    expect(pressed({ metaKey: true, ctrlKey: false })).toBe(
      modifier === "meta",
    );
    expect(pressed({ metaKey: false, ctrlKey: true })).toBe(
      modifier === "ctrl",
    );
    expect(pressed({ metaKey: false, ctrlKey: false })).toBe(false);
  },
);

it("keeps window controls hidden and uses Ctrl if the OS plugin is unavailable", async () => {
  platform.mockImplementation(() => {
    throw new Error("outside Tauri");
  });
  const flags = await import("@/core/platform");
  expect(flags.USE_CUSTOM_WINDOW_CONTROLS).toBe(false);
  expect(flags.MOD_PROP).toBe("ctrl");
  expect(flags.IS_MAC || flags.IS_WINDOWS || flags.IS_LINUX).toBe(false);
});
