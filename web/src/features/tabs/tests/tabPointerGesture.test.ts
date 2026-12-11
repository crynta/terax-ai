import {
  finishTabPointerGesture,
  type TabPointerGesture,
  tabDragStarted,
} from "@/features/tabs/tabPointerGesture";
import { describe, expect, it } from "vitest";

const press: TabPointerGesture = {
  pointerId: 7,
  fromId: 42,
  startX: 120,
  active: false,
};

describe("tab pointer gesture", () => {
  it.each([113, 120, 127])("keeps a small move to %s as a click", (x) => {
    expect(tabDragStarted(press, x)).toBe(false);
    expect(finishTabPointerGesture(press, 7, 0)).toEqual({
      tabId: 42,
      reorder: false,
    });
  });

  it.each([112, 128])("starts a drag in either direction at %s", (x) => {
    expect(tabDragStarted(press, x)).toBe(true);
    const dragging = { ...press, active: true };
    expect(tabDragStarted(dragging, 120)).toBe(true);
    expect(finishTabPointerGesture(dragging, 7, 0)).toEqual({
      tabId: 42,
      reorder: true,
    });
  });

  it("only accepts release of the original primary pointer", () => {
    expect(finishTabPointerGesture(press, 8, 0)).toBeNull();
    expect(finishTabPointerGesture(press, 7, 2)).toBeNull();
    expect(finishTabPointerGesture(null, 7, 0)).toBeNull();
  });
});
