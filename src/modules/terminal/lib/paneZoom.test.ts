import { beforeEach, describe, expect, it } from "vitest";
import { usePaneZoomStore, zoomedLeaf } from "./paneZoom";

describe("zoomedLeaf", () => {
  it("shows the focused pane alone while the tab is zoomed", () => {
    expect(zoomedLeaf(2, [1, 2], 2)).toBe(2);
    expect(zoomedLeaf(2, [1, 2], 1)).toBe(1);
  });

  it("is off without a zoom, for one pane, or once the panes changed", () => {
    expect(zoomedLeaf(undefined, [1, 2], 1)).toBeNull();
    expect(zoomedLeaf(1, [1], 1)).toBeNull();
    expect(zoomedLeaf(2, [1, 2, 3], 3)).toBeNull();
    expect(zoomedLeaf(3, [1, 2], 1)).toBeNull();
    expect(zoomedLeaf(2, [1, 2], 9)).toBeNull();
  });
});

describe("usePaneZoomStore", () => {
  beforeEach(() => usePaneZoomStore.setState({ zoomed: {} }));

  it("toggles a split tab and ignores a single pane", () => {
    const { toggle } = usePaneZoomStore.getState();
    toggle(1, [5]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({});
    toggle(1, [5, 6]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({ 1: 2 });
    toggle(1, [5, 6]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({});
  });

  it("zooms again after the panes changed instead of unzooming", () => {
    const { toggle } = usePaneZoomStore.getState();
    toggle(1, [5, 6]);
    toggle(1, [5, 6, 7]);
    expect(usePaneZoomStore.getState().zoomed).toEqual({ 1: 3 });
  });
});
