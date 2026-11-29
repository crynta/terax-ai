import { expect, it, vi } from "vitest";
import defaults from "../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import {
  DEFAULT_PREFERENCES,
  type Preferences,
  setAutocompleteModel,
  setBackgroundImageId,
  setCustomEndpoints,
} from "../store";
import { usePreferencesStore } from "../preferences";

const { watch, invoke } = vi.hoisted(() => ({
  watch: vi.fn<(name: string, fn: (p: Preferences) => void) => () => void>(),
  invoke: vi.fn(),
}));

vi.mock("../nativeTopics", () => ({ watchNativeTopic: watch }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

it("uses the native defaults for every preference before hydration", () => {
  expect(DEFAULT_PREFERENCES).toEqual(defaults);
});

it("hydrates once, keeps actions private and preserves unchanged selector values", async () => {
  const init = usePreferencesStore.getState().init;
  const ready = init();
  expect(init()).toBe(ready);
  expect(watch).toHaveBeenCalledOnce();
  const [topic, send] = watch.mock.calls[0];
  expect(topic).toBe("settings");
  const first = {
    ...DEFAULT_PREFERENCES,
    init: "future disk key",
    windowVibrancy: true,
  };
  send(first);
  await ready;
  const before = usePreferencesStore.getState();
  expect(before.init).toBe(init);
  expect(before.hydrated).toBe(true);
  expect(before.windowVibrancy).toBe(true);

  send({ ...first, windowVibrancy: false, recentModelIds: [] });
  const after = usePreferencesStore.getState();
  expect(after.windowVibrancy).toBe(false);
  expect(after.recentModelIds).toBe(before.recentModelIds);
});

it("sends nullable updates and coupled model changes as atomic patches", async () => {
  await setBackgroundImageId(null);
  await setAutocompleteModel("openrouter", "vendor/model");
  expect(invoke.mock.calls.map(([name, args]) => [name, args])).toEqual([
    ["settings_update", { patch: { backgroundImageId: null }, durable: false }],
    [
      "settings_update",
      {
        durable: false,
        patch: {
          autocompleteProvider: "openrouter",
          autocompleteModelId: "vendor/model",
        },
      },
    ],
  ]);
});

it("keeps rapid edits ordered when an earlier command fails", async () => {
  invoke.mockClear();
  let reject!: (reason: unknown) => void;
  invoke.mockImplementationOnce(
    () =>
      new Promise((_, fail) => {
        reject = fail;
      }),
  );
  const first = setBackgroundImageId("one");
  const second = setBackgroundImageId("two");
  await Promise.resolve();
  expect(invoke).toHaveBeenCalledOnce();
  reject({ backgroundImageId: "unavailable" });
  await expect(first).rejects.toEqual({ backgroundImageId: "unavailable" });
  await second;
  expect(invoke.mock.calls[1][1]).toEqual({
    patch: { backgroundImageId: "two" },
    durable: false,
  });
});


it("passes durable endpoint save failures through the preference queue", async () => {
  const failure = { store: "The settings file could not be replaced" };
  invoke.mockRejectedValueOnce(failure);
  await expect(setCustomEndpoints([], true)).rejects.toBe(failure);
  expect(invoke).toHaveBeenLastCalledWith(
    "settings_update",
    { patch: { customEndpoints: [] }, durable: true },
    undefined,
  );
});
