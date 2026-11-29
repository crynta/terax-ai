import { expect, it, vi } from "vitest";
import {
  deleteCustomTheme,
  listCustomThemes,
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

it("releases a one-time theme read even when a cached snapshot arrives synchronously", async () => {
  const release = vi.fn();
  watch.mockImplementationOnce((topic, send) => {
    expect(topic).toBe("themes:custom");
    send([theme]);
    return release;
  });
  await expect(listCustomThemes()).resolves.toEqual([theme]);
  expect(release).toHaveBeenCalledOnce();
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

it("delegates upsert and deletion to the single native writer", async () => {
  await saveCustomTheme(theme);
  await deleteCustomTheme(theme.id);
  expect(invoke.mock.calls.map(([name, args]) => [name, args])).toEqual([
    ["themes_custom_save", { theme }],
    ["themes_custom_delete", { id: "one" }],
  ]);
});
