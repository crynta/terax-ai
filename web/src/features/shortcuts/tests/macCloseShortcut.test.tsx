import { installShortcuts } from "@/features/shortcuts/shortcuts";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const listen = vi.hoisted(() =>
  vi.fn<(name: string, handler: () => void) => Promise<() => void>>(),
);

vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ listen }),
}));

afterEach(() => {
  cleanup();
  listen.mockReset();
});

it("routes native Cmd+W through the tab shortcut while a preview has focus", async () => {
  const close = vi.fn();
  const stop = vi.fn();
  let pending = false;
  listen.mockResolvedValue(stop);
  const view = render(() => {
    installShortcuts({
      handlers: () => ({ "tab.close": close }),
      isDisabled: () => pending,
    });
    return <iframe title="Preview" />;
  });
  const preview = view.getByTitle("Preview");
  preview.focus();
  expect(document.activeElement).toBe(preview);
  expect(listen).toHaveBeenCalledExactlyOnceWith(
    "terax:close-shortcut",
    expect.any(Function),
  );
  const invoke = listen.mock.calls[0][1];
  invoke();
  expect(close).toHaveBeenCalledOnce();
  pending = true;
  invoke();
  expect(close).toHaveBeenCalledOnce();
  await Promise.resolve();
  view.unmount();
  expect(stop).toHaveBeenCalledOnce();
  pending = false;
  invoke();
  expect(close).toHaveBeenCalledOnce();
});

it("uses the current Cmd+W assignment without registering a second menu listener", () => {
  const [custom, setCustom] = createSignal(false);
  const close = vi.fn();
  const open = vi.fn();
  listen.mockResolvedValue(vi.fn());
  render(() => {
    installShortcuts({
      handlers: () => ({ "tab.close": close, "tab.new": open }),
      user: () =>
        custom()
          ? {
              "tab.close": [{ key: "l", meta: true }],
              "tab.new": [{ key: "w", meta: true }],
            }
          : undefined,
    });
    return null;
  });
  const invoke = listen.mock.calls[0][1];
  invoke();
  expect(close).toHaveBeenCalledOnce();
  setCustom(true);
  flush();
  invoke();
  expect(open).toHaveBeenCalledOnce();
  expect(close).toHaveBeenCalledOnce();
  window.dispatchEvent(
    new KeyboardEvent("keydown", { key: "l", metaKey: true }),
  );
  expect(close).toHaveBeenCalledTimes(2);
  expect(listen).toHaveBeenCalledOnce();
});

it("honors a disabled binding and tears down a late subscription", async () => {
  const close = vi.fn();
  const stop = vi.fn();
  listen.mockResolvedValue(stop);
  const view = render(() => {
    installShortcuts({
      handlers: () => ({ "tab.close": close }),
      user: () => ({ "tab.close": [] }),
    });
    return null;
  });
  const invoke = listen.mock.calls[0][1];
  invoke();
  expect(close).not.toHaveBeenCalled();
  view.unmount();
  await Promise.resolve();
  expect(stop).toHaveBeenCalledOnce();
});
