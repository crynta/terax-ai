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

vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    disconnect() {}
  },
);
afterEach(cleanup);

it("opens and closes one chat from its button and its shortcut, and keeps it", () => {
  const chat = vi.fn((props: { visible: boolean }) => (
    <textarea aria-label="Message" hidden={!props.visible} />
  ));
  const { getByRole, queryByRole, container } = render(() => (
    <App registry={{ chat }} />
  ));
  const ask = getByRole("button", { name: /Ask Terax/ });
  expect(chat).not.toHaveBeenCalled();
  fireEvent.click(ask);
  flush();
  const message = getByRole("textbox", { name: "Message" });
  fireEvent.input(message, { target: { value: "draft" } });
  expect(ask.getAttribute("aria-expanded")).toBe("true");
  // Nothing of it stays at the bottom of the window.
  expect(container.querySelector("[data-input-bar]")).toBeNull();

  const toggle = new KeyboardEvent("keydown", {
    key: "i",
    metaKey: true,
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(toggle);
  flush();
  expect(toggle.defaultPrevented).toBe(true);
  expect(queryByRole("textbox", { name: "Message" })).toBeNull();
  fireEvent.click(ask);
  flush();
  expect(getByRole("textbox", { name: "Message" })).toBe(message);
  expect((message as HTMLTextAreaElement).value).toBe("draft");
  expect(chat).toHaveBeenCalledOnce();
});
