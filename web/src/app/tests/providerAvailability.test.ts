import { commands } from "@/core/settingsBindings";
import { createRoot, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { providerAvailability } from "../providerAvailability";

vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsKeyMasks: vi.fn() },
}));
const hooks = vi.hoisted(() => ({ subscribe: vi.fn(), stop: vi.fn() }));
vi.mock("@/core/providerKeys", () => ({
  listenProviderKeysChanged: hooks.subscribe,
}));

it("uses the newest keyring reply when settings change during startup", async () => {
  hooks.subscribe.mockReturnValue(hooks.stop);
  let resolve!: (masks: (string | null)[]) => void;
  vi.mocked(commands.settingsKeyMasks)
    .mockReturnValueOnce(
      new Promise((done) => {
        resolve = done;
      }),
    )
    .mockResolvedValueOnce(["masked"]);
  const view = createRoot((dispose) => ({
    dispose,
    ...providerAvailability(true, () => undefined, vi.fn()),
  }));
  const refresh = hooks.subscribe.mock.calls[0][0];
  await refresh();
  flush();
  expect(view.available("openai")).toBe(true);
  expect(view.available("anthropic")).toBe(false);
  resolve([]);
  await Promise.resolve();
  flush();
  expect(view.configured()).toBe(true);
  view.dispose();
  expect(hooks.stop).toHaveBeenCalledOnce();
});
