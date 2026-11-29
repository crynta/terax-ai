import { expect, it, vi } from "vitest";
import {
  deleteCustomTheme,
  getCustomTheme,
  saveCustomTheme,
  watchCustomThemes,
} from "../customThemes";
import type { Theme } from "../types";

const { watch, invoke } = vi.hoisted(() => ({
  watch: vi.fn<(name: string, fn: (themes: Theme[]) => void) => () => void>(),
  invoke: vi.fn(),
}));

vi.mock("@/modules/settings/nativeTopics", () => ({ watchNativeTopic: watch }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const theme: Theme = { id: "one", name: "One", variants: { dark: {} } };

it("reads the requested theme from native state without subscribing", async () => {
  invoke.mockResolvedValueOnce(theme);
  await expect(getCustomTheme(theme.id)).resolves.toEqual(theme);
  expect(invoke).toHaveBeenLastCalledWith("themes_custom_get", { id: "one" }, undefined);
  expect(watch).not.toHaveBeenCalled();
});

it("delivers replacement lists and releases persistent subscriptions", () => {
  const release = vi.fn();
  watch.mockReturnValueOnce(release);
  const listener = vi.fn();
  const stop = watchCustomThemes(listener);
  const [topic, send] = watch.mock.lastCall!;
  send([]);
  send([theme]);
  expect(topic).toBe("themes:custom");
  expect(listener.mock.calls).toEqual([[[]], [[theme]]]);
  stop();
  expect(release).toHaveBeenCalledOnce();
});

it("uses debounced edits and forwards a durable save failure to the importer", async () => {
  invoke.mockClear();
  const failure = "terax-custom-themes.json could not be replaced";
  invoke.mockResolvedValueOnce(null).mockRejectedValueOnce(failure);
  await saveCustomTheme(theme);
  await expect(saveCustomTheme(theme, true)).rejects.toBe(failure);
  await deleteCustomTheme(theme.id);
  expect(invoke.mock.calls.map(([name, args]) => [name, args])).toEqual([
    ["themes_custom_save", { theme, durable: false }],
    ["themes_custom_save", { theme, durable: true }],
    ["themes_custom_delete", { id: "one" }],
  ]);
});
