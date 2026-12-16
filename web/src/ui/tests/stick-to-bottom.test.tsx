import { StickToBottom, useStickToBottomContext } from "@/ui/stick-to-bottom";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { flush, Show } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

let notifyResize: () => void;
const disconnect = vi.fn();

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ["requestAnimationFrame", "cancelAnimationFrame"],
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(onResize: () => void) {
        notifyResize = onResize;
      }
      observe() {}
      disconnect = disconnect;
    },
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  disconnect.mockClear();
});

function ScrollButton() {
  const follow = useStickToBottomContext();
  return (
    <Show when={!follow.isAtBottom()}>
      <button
        type="button"
        onClick={() => void follow.scrollToBottom("instant")}
      >
        Jump to latest
      </button>
    </Show>
  );
}

function renderConversation(initial: "instant" | "smooth" | false) {
  let height = 500;
  const view = render(() => (
    <StickToBottom role="log" initial={initial} resize={initial || "instant"}>
      <StickToBottom.Content>
        <p>Conversation</p>
      </StickToBottom.Content>
      <ScrollButton />
    </StickToBottom>
  ));
  const viewport = view.getByText("Conversation").parentElement?.parentElement;
  if (!viewport) throw new Error("Conversation scroller missing");
  Object.defineProperties(viewport, {
    clientHeight: { get: () => 100 },
    scrollHeight: { get: () => height },
  });
  const setHeight = (next: number) => {
    height = next;
  };
  const resizeTo = (next: number) => {
    setHeight(next);
    notifyResize();
    vi.advanceTimersToNextFrame();
    flush();
  };
  return { viewport, resizeTo, setHeight, ...view };
}

it("follows streaming growth, releases on an upward wheel gesture and resumes explicitly", () => {
  const view = renderConversation("instant");
  view.resizeTo(600);
  expect(view.viewport.scrollTop).toBe(500);

  fireEvent.wheel(view.viewport, { deltaY: -120 });
  view.viewport.scrollTop = 200;
  fireEvent.scroll(view.viewport);
  view.resizeTo(660);
  expect(view.viewport.scrollTop).toBe(200);

  fireEvent.click(view.getByRole("button", { name: "Jump to latest" }));
  vi.advanceTimersToNextFrame();
  flush();
  expect(view.viewport.scrollTop).toBe(560);
  expect(view.queryByRole("button")).toBeNull();

  view.resizeTo(680);
  expect(view.viewport.scrollTop).toBe(580);
  view.unmount();
  expect(disconnect).toHaveBeenCalledOnce();
});

it("keeps initial false at the top and resumes following after scrolling near the bottom", () => {
  const view = renderConversation(false);
  view.resizeTo(600);
  expect(view.viewport.scrollTop).toBe(0);
  expect(view.getByRole("button", { name: "Jump to latest" })).toBeTruthy();

  view.viewport.scrollTop = 470;
  fireEvent.scroll(view.viewport);
  flush();
  expect(view.queryByRole("button")).toBeNull();

  view.resizeTo(650);
  expect(view.viewport.scrollTop).toBe(550);
});

it("animates toward the live bottom while the stream keeps growing", () => {
  const view = renderConversation("smooth");
  view.resizeTo(600);
  const firstFrame = view.viewport.scrollTop;
  expect(firstFrame).toBeGreaterThan(0);
  expect(firstFrame).toBeLessThan(500);

  view.resizeTo(850);
  expect(view.viewport.scrollTop).toBeGreaterThan(firstFrame);
  vi.advanceTimersByTime(3000);
  flush();
  expect(view.viewport.scrollTop).toBe(750);
  expect(vi.getTimerCount()).toBe(0);
});

it("releases an upward scroll delivered before a content-growth observation", () => {
  const view = renderConversation("instant");
  view.resizeTo(600);
  view.setHeight(660);
  view.viewport.scrollTop = 300;
  fireEvent.scroll(view.viewport);
  view.resizeTo(660);
  expect(view.viewport.scrollTop).toBe(300);
  expect(view.getByRole("button", { name: "Jump to latest" })).toBeTruthy();
});

it("keeps following after the browser clamps scrollTop on shrink", () => {
  const view = renderConversation("instant");
  view.resizeTo(600);
  view.setHeight(500);
  view.viewport.scrollTop = 400;
  fireEvent.scroll(view.viewport);
  view.resizeTo(650);
  expect(view.viewport.scrollTop).toBe(550);
});

it("forwards every nested content ref to the inner content element", () => {
  const first = vi.fn();
  const second = vi.fn();
  const { getByText } = render(() => (
    <StickToBottom>
      <StickToBottom.Content ref={[first, [second]]}>
        <p>Conversation</p>
      </StickToBottom.Content>
    </StickToBottom>
  ));
  const content = getByText("Conversation").parentElement;
  expect(first).toHaveBeenCalledExactlyOnceWith(content);
  expect(second).toHaveBeenCalledExactlyOnceWith(content);
});
