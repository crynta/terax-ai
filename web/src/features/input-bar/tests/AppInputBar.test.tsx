import { App } from "@/app/App";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/app/providerAvailability", () => ({
  providerAvailability: () => ({
    configured: () => true,
    ready: () => true,
    available: () => true,
  }),
}));
vi.mock("@/core/state", () => ({ useTopic: () => ({}) }));
vi.mock("@/core/workspace", () => ({
  workspaceTopics: () => ({
    workspace: () => undefined,
    space: () => undefined,
  }),
}));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("opens the docked chat seam from the status bar and closes it with the AI shortcut", () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  const { getByRole, queryByRole } = render(() => (
    <App registry={{ chat: () => <textarea aria-label="Agent prompt" /> }} />
  ));
  fireEvent.click(getByRole("button", { name: /Open AI agent/ }));
  flush();
  expect(getByRole("textbox", { name: "Agent prompt" })).toBeTruthy();
  expect(queryByRole("dialog")).toBeNull();

  const toggle = new KeyboardEvent("keydown", {
    key: "i",
    metaKey: true,
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(toggle);
  flush();
  expect(toggle.defaultPrevented).toBe(true);
  expect(queryByRole("textbox", { name: "Agent prompt" })).toBeNull();
});
