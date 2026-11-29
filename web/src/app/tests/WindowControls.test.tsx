import { WindowControls } from "@/app/WindowControls";
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const platform = vi.hoisted(() => ({ custom: true }));
const nativeWindow = vi.hoisted(() => ({
  minimize: vi.fn(),
  toggleMaximize: vi.fn(),
  close: vi.fn(),
  isMaximized: vi.fn(),
  onResized: vi.fn(),
}));

vi.mock("@shared/lib/platform", () => ({
  get USE_CUSTOM_WINDOW_CONTROLS() {
    return platform.custom;
  },
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => nativeWindow,
}));

afterEach(cleanup);
beforeEach(() => {
  vi.resetAllMocks();
  platform.custom = true;
});

it("uses native controls only on platforms with custom caption buttons", () => {
  platform.custom = false;
  const { container } = render(() => <WindowControls />);
  expect(container.children).toHaveLength(0);
  expect(nativeWindow.isMaximized).not.toHaveBeenCalled();
});

it("wires the caption actions, refreshes after resize and disposes late subscriptions", async () => {
  const [closeOnly, setCloseOnly] = createSignal(false);
  const dispose = vi.fn();
  let resize!: () => void;
  let finishListening!: () => void;

  nativeWindow.onResized.mockImplementation((callback: () => void) => {
    resize = callback;
    return new Promise<() => void>((resolve) => {
      finishListening = () => resolve(dispose);
    });
  });
  nativeWindow.isMaximized.mockResolvedValue(false);
  const { getByRole, queryByRole } = render(() => (
    <WindowControls closeOnly={closeOnly()} />
  ));

  getByRole("button", { name: "Minimize" }).click();
  getByRole("button", { name: "Maximize" }).click();
  getByRole("button", { name: "Close" }).click();

  expect(nativeWindow.minimize).toHaveBeenCalledOnce();
  expect(nativeWindow.toggleMaximize).toHaveBeenCalledOnce();
  expect(nativeWindow.close).toHaveBeenCalledOnce();

  nativeWindow.isMaximized.mockResolvedValue(true);
  resize();
  await waitFor(() =>
    expect(getByRole("button", { name: "Restore" })).toBeDefined(),
  );

  setCloseOnly(true);
  flush();
  expect(queryByRole("button", { name: "Minimize" })).toBeNull();
  expect(getByRole("button", { name: "Close" })).toBeDefined();
  finishListening();
  await Promise.resolve();
  expect(dispose).toHaveBeenCalledOnce();
});
