import { describe, expect, it, vi } from "vitest";
import { cancelPaneDrag, trackPaneDrag } from "./paneDrag";

describe("trackPaneDrag", () => {
  it("lets the drag of a pane be cancelled from outside its grip", () => {
    const cancel = vi.fn();
    const release = trackPaneDrag(3, cancel);
    cancelPaneDrag(4);
    expect(cancel).not.toHaveBeenCalled();
    cancelPaneDrag(3);
    expect(cancel).toHaveBeenCalledTimes(1);
    release();
  });

  it("forgets a drag that ended on its own", () => {
    const cancel = vi.fn();
    trackPaneDrag(5, cancel)();
    cancelPaneDrag(5);
    expect(cancel).not.toHaveBeenCalled();
  });

  it("ends an older drag when a new one starts", () => {
    const first = vi.fn();
    trackPaneDrag(6, first);
    const release = trackPaneDrag(7, vi.fn());
    expect(first).toHaveBeenCalledTimes(1);
    release();
  });
});
