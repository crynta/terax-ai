import ChatSurface from "@/features/chat/ChatSurface";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/features/chat/ChatPane", () => ({
  default: () => (
    <textarea
      aria-label="Message"
      onKeyDown={(event) => {
        // Suggestions are open while the text starts with @.
        if (event.currentTarget.value.startsWith("@")) event.preventDefault();
      }}
    />
  ),
}));

afterEach(cleanup);

const frame = () => new Promise((resolve) => requestAnimationFrame(resolve));

function setup() {
  const [visible, setVisible] = createSignal(false);
  const [asked, setAsked] = createSignal(0);
  const onClose = vi.fn(() => setVisible(false));
  render(() => (
    <>
      <textarea aria-label="Terminal" />
      <ChatSurface
        visible={visible()}
        asked={asked()}
        onClose={onClose}
        onOpenSettings={vi.fn()}
      />
    </>
  ));
  return { setVisible, setAsked, onClose };
}

it("takes the keyboard when a person opens it, never when it asks for a permission", async () => {
  const { setVisible, setAsked } = setup();
  const terminal = screen.getByLabelText("Terminal");
  terminal.focus();
  setVisible(true);
  flush();
  await frame();
  expect(screen.getByRole("textbox", { name: "Message" })).toBeDefined();
  expect(document.activeElement).toBe(terminal);
  setAsked(1);
  flush();
  await frame();
  expect(document.activeElement).toBe(screen.getByLabelText("Message"));
  terminal.focus();
  setVisible(false);
  flush();
  setVisible(true);
  flush();
  await frame();
  expect(document.activeElement).toBe(terminal);
});

it("closes on Escape, but leaves the one that closes suggestions or ends a composition", () => {
  const { setVisible, onClose } = setup();
  setVisible(true);
  flush();
  const message = screen.getByLabelText<HTMLTextAreaElement>("Message");
  fireEvent.keyDown(screen.getByLabelText("Terminal"), { key: "Escape" });
  message.value = "@src";
  fireEvent.keyDown(message, { key: "Escape" });
  message.value = "";
  fireEvent.keyDown(message, { key: "Escape", keyCode: 229 });
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.keyDown(message, { key: "Escape" });
  flush();
  expect(onClose).toHaveBeenCalledOnce();
});
