import { describe, expect, it, vi } from "vitest";
import { FakeTextArea } from "../../../ghostty/input/fakeTextArea";
import {
  TERMINAL_INPUT_PLACEHOLDER as PLACEHOLDER,
  TerminalInputProxy,
} from "../../../ghostty/input/TerminalInputProxy";
import { TerminalNativeSelection } from "../../../ghostty/input/TerminalNativeSelection";

function harness() {
  const target = Object.assign(new EventTarget(), {
    getBoundingClientRect: () => ({ left: 100, top: 50 }),
  });
  const input = new FakeTextArea();
  input.style.cssText = "original";
  input.focus = vi.fn();
  vi.spyOn(input, "select");
  const proxy = new TerminalInputProxy(input as unknown as HTMLTextAreaElement);
  const getSelection = vi.fn(() => "selected output");
  const mouseTracking = vi.fn(() => false);
  const bridge = new TerminalNativeSelection({
    proxy,
    target: target as unknown as HTMLElement,
    input: input as unknown as HTMLTextAreaElement,
    getSelection,
    mouseTracking,
    isMac: true,
  });
  const dispatch = (type: string, values = {}) => {
    const event = Object.assign(new Event(type, { cancelable: true }), {
      button: 2,
      clientX: 150,
      clientY: 100,
      ctrlKey: false,
      shiftKey: false,
      ...values,
    });
    target.dispatchEvent(event);
    return event;
  };
  return { target, input, bridge, getSelection, mouseTracking, dispatch };
}

describe("native terminal text selection", () => {
  it.each([{ button: 2 }, { button: 0, ctrlKey: true }])(
    "exposes selection only for a context click: %s",
    (click) => {
      const h = harness();
      expect(h.getSelection).not.toHaveBeenCalled();
      h.dispatch("pointerdown", click);
      expect(h.input.value).toBe("selected output");
      expect(h.input.style.pointerEvents).toBe("auto");
      expect(h.input.style.left).toBe("40px");
      expect(h.input.focus).toHaveBeenCalledWith({ preventScroll: true });
      expect(h.input.select).toHaveBeenCalledOnce();
      expect(h.dispatch("contextmenu").defaultPrevented).toBe(false);
      h.input.dispatchEvent(new Event("blur"));
      expect(h.input.value).toBe(PLACEHOLDER);
      expect(h.input.style.cssText).toBe("original");
      h.bridge.dispose();
    },
  );

  it("copies output without deleting terminal content for native Cut", () => {
    const h = harness();
    h.dispatch("contextmenu");
    const setData = vi.fn();
    const event = Object.assign(new Event("cut", { cancelable: true }), {
      clipboardData: { setData },
    });
    h.input.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(setData).toHaveBeenCalledWith("text/plain", "selected output");
    h.bridge.dispose();
    expect(h.input.value).toBe(PLACEHOLDER);
    h.dispatch("contextmenu");
    expect(h.input.value).toBe(PLACEHOLDER);
  });

  it("never lets native Copy or Cut put the input placeholder on the clipboard", () => {
    const h = harness();
    h.getSelection.mockReturnValue("");
    h.dispatch("contextmenu");
    expect(h.input.value).toBe(PLACEHOLDER);
    for (const type of ["copy", "cut"]) {
      const setData = vi.fn();
      const event = Object.assign(new Event(type, { cancelable: true }), {
        clipboardData: { setData },
      });
      h.input.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(true);
      expect(setData).not.toHaveBeenCalled();
    }
    h.bridge.dispose();
  });

  it.each(["copy", "cut", "paste"])(
    "releases the field after menu %s even without a blur",
    (type) => {
      const h = harness();
      h.dispatch("contextmenu");
      const event = new Event(type, { cancelable: true });
      h.input.dispatchEvent(event);
      expect(h.input.value).toBe(PLACEHOLDER);
      expect(event.defaultPrevented).toBe(type !== "paste");
      h.bridge.dispose();
    },
  );

  it("does not overwrite a copy already handled by the webview", () => {
    const h = harness();
    h.dispatch("contextmenu");
    const event = new Event("copy", { cancelable: true });
    event.preventDefault();
    h.input.dispatchEvent(event);
    expect(h.getSelection).toHaveBeenCalledOnce();
    expect(h.input.value).toBe(PLACEHOLDER);
    h.bridge.dispose();
  });

  it.each([false, true])(
    "releases the field when the app takes over a prepared menu (Shift %s)",
    (shiftKey) => {
      const h = harness();
      h.mouseTracking.mockReturnValue(shiftKey);
      h.dispatch("pointerdown", { shiftKey });
      expect(h.input.value).toBe("selected output");
      h.mouseTracking.mockReturnValue(true);
      expect(h.dispatch("contextmenu").defaultPrevented).toBe(true);
      expect(h.input.value).toBe(PLACEHOLDER);
      expect(h.getSelection).toHaveBeenCalledOnce();
      h.bridge.dispose();
    },
  );

  it("leaves cancelled clicks alone and releases a cancelled menu", () => {
    const h = harness();
    const cancel = (type: string) => {
      const event = Object.assign(new Event(type, { cancelable: true }), {
        button: 2,
      });
      event.preventDefault();
      h.target.dispatchEvent(event);
    };
    cancel("pointerdown");
    expect(h.getSelection).not.toHaveBeenCalled();
    h.dispatch("pointerdown");
    cancel("contextmenu");
    expect(h.input.value).toBe(PLACEHOLDER);
    expect(h.getSelection).toHaveBeenCalledOnce();
    h.bridge.dispose();
  });

  it("preserves application mouse reporting with a Shift override", () => {
    const h = harness();
    h.mouseTracking.mockReturnValue(true);
    h.dispatch("pointerdown");
    expect(h.getSelection).not.toHaveBeenCalled();
    expect(h.dispatch("contextmenu").defaultPrevented).toBe(true);
    expect(h.dispatch("contextmenu", { shiftKey: true }).defaultPrevented).toBe(
      false,
    );
    expect(h.input.value).toBe("selected output");
    h.bridge.reset();
    expect(h.input.value).toBe(PLACEHOLDER);
    h.bridge.dispose();
  });
});
