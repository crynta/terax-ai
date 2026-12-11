import { SettingsError } from "@/features/settings/form";
import { SettingsWindow } from "@/features/settings/SettingsWindow";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const bridge = vi.hoisted(() => ({
  read: (): unknown => undefined,
  listener: undefined as undefined | ((event: { payload: string }) => void),
  stop: vi.fn(),
  unlockModels: undefined as undefined | (() => void),
}));
vi.mock("@/core/state", () => ({
  useTopic: () => ({
    get value() {
      return bridge.read();
    },
  }),
}));
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen: async (name: string, listener: typeof bridge.listener) => {
      expect(name).toBe("terax:settings-tab");
      bridge.listener = listener;
      return bridge.stop;
    },
  }),
}));
vi.mock("@/app/WindowControls", () => ({ WindowControls: () => null }));
vi.mock("../ModelsSection", async () => {
  await new Promise<void>((resolve) => {
    bridge.unlockModels = resolve;
  });
  return {
    ModelsSection: () => {
      const [error, setError] = createSignal("");
      return (
        <>
          <h1>Models</h1>
          <button type="button" onClick={() => setError("Connection failed")}>
            Connect
          </button>
          <SettingsError message={error()} />
        </>
      );
    },
  };
});
vi.mock("../AboutSection", () => ({ AboutSection: () => <h1>About</h1> }));
vi.mock("../GeneralSection", () => ({
  GeneralSection: () => <h1>General</h1>,
}));

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
});

it("waits for the settings snapshot and handles legacy links, native navigation and keyboard focus", async () => {
  const [ready, setReady] = createSignal(false);
  bridge.read = () => (ready() ? {} : undefined);
  window.history.replaceState(null, "", "/settings.html?tab=connections");
  const view = render(() => <SettingsWindow />);
  expect(view.getByRole("status").textContent).toBe("Loading settings…");
  expect(
    view.getByRole("tab", { name: "Models" }).getAttribute("aria-selected"),
  ).toBe("true");
  setReady(true);
  flush();
  expect(await view.findByText("Loading…")).toBeTruthy();
  await vi.waitFor(() => expect(bridge.unlockModels).toBeTypeOf("function"));
  bridge.unlockModels?.();
  expect(await view.findByRole("heading", { name: "Models" })).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "Connect" }));
  flush();
  expect(view.getByRole("alert").textContent).toBe("Connection failed");
  bridge.listener?.({ payload: "about" });
  flush();
  expect(await view.findByRole("heading", { name: "About" })).toBeTruthy();
  expect(view.queryByRole("alert")).toBeNull();
  bridge.listener?.({ payload: "unknown" });
  flush();
  const about = view.getByRole("tab", { name: "About" });
  expect(about.getAttribute("aria-selected")).toBe("true");
  fireEvent.keyDown(about, { key: "Home" });
  flush();
  expect(document.activeElement).toBe(
    view.getByRole("tab", { name: "General" }),
  );
  expect(await view.findByRole("heading", { name: "General" })).toBeTruthy();
  view.unmount();
  await vi.waitFor(() => expect(bridge.stop).toHaveBeenCalledOnce());
});
