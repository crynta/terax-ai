import type { GhosttyTerminalModelApi } from "@shared/modules/terminal/ghostty/GhosttyTerminalModel";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import TerminalAccessibleOutput from "../TerminalAccessibleOutput";

const presentation = vi.hoisted(() => ({
  setVisibility: (_visible: boolean) => {},
  unsubscribe: vi.fn(),
}));
vi.mock("@shared/modules/terminal/ghostty/windowPresentation", () => ({
  subscribeWindowPresentation(callback: (state: { visible: boolean }) => void) {
    presentation.setVisibility = (visible) => callback({ visible });
    callback({ visible: true });
    return presentation.unsubscribe;
  },
}));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

it("caps and throttles visible output, exposes history keys, and pauses while hidden", async () => {
  vi.useFakeTimers();
  const [focused, setFocused] = createSignal(true);
  const [visible, setVisible] = createSignal(true);
  const read = vi.fn().mockResolvedValue("x".repeat(70_000));
  const scrollBy = vi.fn();
  const scrollToBottom = vi.fn();
  const unsubscribe = vi.fn();
  let emitDamage: () => void = () => {};
  const model = {
    rows: 400,
    cols: 80,
    viewportOriginLine: () => 999,
    selectionTextAsync: read,
    subscribeDamage: (callback: () => void) => {
      emitDamage = callback;
      return unsubscribe;
    },
    scrollBy,
    scrollToBottom,
  } as Partial<GhosttyTerminalModelApi> as GhosttyTerminalModelApi;
  const onExit = vi.fn();
  render(() => (
    <TerminalAccessibleOutput
      model={model}
      visible={visible()}
      focused={focused()}
      onExit={onExit}
    />
  ));
  flush();

  emitDamage();
  emitDamage();
  await vi.advanceTimersByTimeAsync(249);
  expect(read).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  flush();
  expect(read).toHaveBeenCalledExactlyOnceWith({
    anchor: { line: 999, column: 0 },
    focus: { line: 1254, column: 79 },
    rectangular: false,
  });
  const output = screen.getByRole("document", { name: /Terminal output/ });
  const announcement = screen.getByRole("status");
  expect(output.textContent).toHaveLength(64 * 1024);
  expect(announcement.getAttribute("aria-live")).toBe("polite");
  fireEvent.keyDown(output, { key: "PageUp" });
  fireEvent.keyDown(output, { key: "End", ctrlKey: true });
  fireEvent.keyDown(output, { key: "Escape" });
  expect(scrollBy).toHaveBeenCalledWith(-400);
  expect(scrollToBottom).toHaveBeenCalledOnce();
  expect(onExit).toHaveBeenCalledOnce();

  setFocused(false);
  flush();
  expect(announcement.getAttribute("aria-live")).toBe("off");
  expect(announcement.textContent).toBe("");
  emitDamage();
  presentation.setVisibility(false);
  await vi.advanceTimersByTimeAsync(250);
  expect(read).toHaveBeenCalledOnce();
  setVisible(false);
  flush();
  expect(unsubscribe).toHaveBeenCalledOnce();
  expect(presentation.unsubscribe).toHaveBeenCalledOnce();
  expect(output.tabIndex).toBe(-1);
});
