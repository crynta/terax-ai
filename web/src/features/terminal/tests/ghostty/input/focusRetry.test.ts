import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { focusUntilActive } from "../../../ghostty/input/focusRetry";

const body = {};
const pane = document.createElement("div");
const target = document.createElement("textarea");
const find = document.createElement("input");

function setActive(element: unknown) {
  (document as { activeElement: unknown }).activeElement = element;
}

beforeEach(() => {
  pane.dataset.paneLeaf = "7";
  pane.dataset.paneFocused = "true";
  pane.append(target, find);
  vi.useFakeTimers();
  vi.stubGlobal("document", { activeElement: body, body });
});

afterEach(() => {
  pane.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("focusUntilActive", () => {
  it("focuses once when the first attempt sticks", () => {
    const focus = vi.fn(() => setActive(target));
    focusUntilActive(target, focus, () => true);
    vi.runAllTimers();
    expect(focus).toHaveBeenCalledTimes(1);
  });

  it("retries on the schedule until the focus lands", () => {
    let attempts = 0;
    const focus = vi.fn(() => {
      attempts += 1;
      if (attempts === 3) setActive(target);
    });
    focusUntilActive(target, focus, () => true);
    expect(focus).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(15);
    expect(focus).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(1);
    expect(focus).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(48);
    expect(focus).toHaveBeenCalledTimes(3);
    vi.runAllTimers();
    expect(focus).toHaveBeenCalledTimes(3);
  });

  it("gives up after the last delay", () => {
    const focus = vi.fn();
    focusUntilActive(target, focus, () => true, [1, 2]);
    vi.runAllTimers();
    expect(focus).toHaveBeenCalledTimes(3);
  });

  it("retries a refused focus while the active pane itself holds focus", () => {
    setActive(pane);
    const focus = vi
      .fn(() => setActive(target))
      .mockImplementationOnce(() => {});
    focusUntilActive(target, focus, () => true);
    expect(document.activeElement).toBe(pane);
    vi.advanceTimersByTime(16);
    expect(document.activeElement).toBe(target);
    expect(focus).toHaveBeenCalledTimes(2);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("stops if a different input in the same pane takes focus", () => {
    setActive(pane);
    const focus = vi.fn();
    focusUntilActive(target, focus, () => true);
    setActive(find);
    vi.runAllTimers();
    expect(focus).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(find);
  });

  it("does not enter an inactive pane or a different pane", () => {
    const focus = vi.fn();
    setActive(pane);
    pane.removeAttribute("data-pane-focused");
    focusUntilActive(target, focus, () => true);
    pane.dataset.paneFocused = "true";
    setActive(pane.cloneNode());
    focusUntilActive(target, focus, () => true);
    vi.runAllTimers();
    expect(focus).not.toHaveBeenCalled();
  });

  it("does not take focus from an element the user moved to", () => {
    const focus = vi.fn();
    focusUntilActive(target, focus, () => true);
    setActive({});
    vi.runAllTimers();
    expect(focus).toHaveBeenCalledTimes(1);
  });

  it("does not start when another element already holds the focus", () => {
    const focus = vi.fn();
    setActive({});
    focusUntilActive(target, focus, () => true);
    vi.runAllTimers();
    expect(focus).not.toHaveBeenCalled();
  });

  it("does nothing when the target already has the focus", () => {
    const focus = vi.fn();
    setActive(target);
    focusUntilActive(target, focus, () => true);
    vi.runAllTimers();
    expect(focus).not.toHaveBeenCalled();
  });

  it("does not start after the pane becomes ineligible during the lazy import", () => {
    const focus = vi.fn();
    focusUntilActive(target, focus, () => false);
    vi.runAllTimers();
    expect(focus).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("abandons the old pane when both panes initially refuse focus", () => {
    const other = target.ownerDocument.createElement("textarea");
    let activePane = target;
    let refusesFocus = true;
    const focusOld = vi.fn(() => {
      if (!refusesFocus) setActive(target);
    });
    const focusNew = vi.fn(() => {
      if (!refusesFocus) setActive(other);
    });
    focusUntilActive(target, focusOld, () => activePane === target);
    activePane = other;
    focusUntilActive(other, focusNew, () => activePane === other);
    refusesFocus = false;
    vi.advanceTimersByTime(16);
    expect(focusOld).toHaveBeenCalledTimes(1);
    expect(focusNew).toHaveBeenCalledTimes(2);
    expect(document.activeElement).toBe(other);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("stops when cancelled", () => {
    const focus = vi.fn();
    const cancel = focusUntilActive(target, focus, () => true);
    cancel();
    vi.runAllTimers();
    expect(focus).toHaveBeenCalledTimes(1);
  });
});
