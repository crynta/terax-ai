import { beforeEach, describe, expect, it } from "vitest";
import {
  liveZooms,
  paneSetKey,
  usePaneZoomStore,
  zoomedLeaf,
} from "./paneZoom";

describe("zoomedLeaf", () => {
  it("shows the focused pane alone while the tab is zoomed", () => {
    expect(zoomedLeaf("1,2", [1, 2], 2)).toBe(2);
    expect(zoomedLeaf("1,2", [2, 1], 1)).toBe(1);
  });

  it("is off without a zoom, for one pane, or once the panes changed", () => {
    expect(zoomedLeaf(undefined, [1, 2], 1)).toBeNull();
    expect(zoomedLeaf("1", [1], 1)).toBeNull();
    expect(zoomedLeaf("1,2", [1, 2, 3], 3)).toBeNull();
    expect(zoomedLeaf("1,2,3", [1, 2], 1)).toBeNull();
    expect(zoomedLeaf("1,2", [1, 2], 9)).toBeNull();
  });

  it("does not come back when a closed pane is replaced by a new one", () => {
    // Zoomed with 1, 2, 3; 3 closes; a split adds 4: still three panes.
    expect(zoomedLeaf(paneSetKey([1, 2, 3]), [1, 2, 4], 4)).toBeNull();
  });
});

describe("liveZooms", () => {
  it("drops zooms of closed tabs and of tabs whose panes changed", () => {
    const zoomed = { 1: "1,2", 2: "3,4", 3: "5,6" };
    const tabs = new Map<number, readonly number[]>([
      [1, [2, 1]],
      [3, [5, 7]],
    ]);
    expect(liveZooms(zoomed, tabs)).toEqual({ 1: "1,2" });
  });

  it("returns the same object when nothing changed", () => {
    const zoomed = { 1: "1,2" };
    expect(liveZooms(zoomed, new Map([[1, [1, 2]]]))).toBe(zoomed);
  });
});

describe("usePaneZoomStore", () => {
  beforeEach(() => usePaneZoomStore.setState({ zoomed: {} }));

  it("toggles a split tab and ignores a single pane", () => {
    const { toggle } = usePaneZoomStore.getState();
    toggle(1, [5]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({});
    toggle(1, [5, 6]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({ 1: "5,6" });
    toggle(1, [5, 6]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({});
  });

  it("zooms again after the panes changed instead of unzooming", () => {
    const { toggle } = usePaneZoomStore.getState();
    toggle(1, [5, 6]);
    toggle(1, [5, 6, 7]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({ 1: "5,6,7" });
  });

  it("prunes zooms that no longer apply", () => {
    const { toggle, prune } = usePaneZoomStore.getState();
    toggle(1, [5, 6, 7]);
    toggle(2, [8, 9]);
    prune(new Map([[1, [5, 6]]]));
    expect(usePaneZoomStore.getState().zoomed).toEqual({});
  });
});
