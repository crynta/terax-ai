import { describe, expect, it } from "vitest";
import { coercePaneGap } from "@/modules/settings/store";
import {
  ALL_EDGES,
  childEdges,
  PANE_CARD_RADIUS,
  paneCardRadii,
  paneGapPx,
} from "@/modules/terminal/lib/paneGap";

const R = PANE_CARD_RADIUS;

describe("pane gap", () => {
  it("reads stored values and falls back to 8", () => {
    expect(coercePaneGap("off")).toBe("off");
    expect(coercePaneGap("12")).toBe("12");
    expect(coercePaneGap(4)).toBe("4");
    expect(coercePaneGap(undefined)).toBe("8");
    expect(coercePaneGap("16")).toBe("8");
    expect(coercePaneGap(null)).toBe("8");
  });

  it("keeps a 1 px divider when gaps are off", () => {
    expect(paneGapPx("off")).toBe(1);
    expect(paneGapPx("4")).toBe(4);
    expect(paneGapPx("8")).toBe(8);
    expect(paneGapPx("12")).toBe(12);
  });

  it("passes the outer edges down a split", () => {
    const left = childEdges(ALL_EDGES, "row", 0, 2);
    const right = childEdges(ALL_EDGES, "row", 1, 2);
    expect(left).toEqual({ top: true, right: false, bottom: true, left: true });
    expect(right).toEqual({
      top: true,
      right: true,
      bottom: true,
      left: false,
    });

    const top = childEdges(right, "col", 0, 2);
    const bottom = childEdges(right, "col", 1, 2);
    expect(top).toEqual({ top: true, right: true, bottom: false, left: false });
    expect(bottom).toEqual({
      top: false,
      right: true,
      bottom: true,
      left: false,
    });

    const middle = childEdges(ALL_EDGES, "row", 1, 3);
    expect(middle).toEqual({
      top: true,
      right: false,
      bottom: true,
      left: false,
    });
  });

  it("rounds every card when there are gaps", () => {
    const inner = { top: false, right: false, bottom: false, left: false };
    expect(paneCardRadii("4", inner)).toEqual([R, R, R, R]);
    expect(paneCardRadii("12", ALL_EDGES)).toEqual([R, R, R, R]);
  });

  it("rounds only the outer corners of the sheet when gaps are off", () => {
    expect(paneCardRadii("off", ALL_EDGES)).toEqual([R, R, R, R]);
    const left = childEdges(ALL_EDGES, "row", 0, 2);
    expect(paneCardRadii("off", left)).toEqual([R, 0, 0, R]);
    const topRight = childEdges(
      childEdges(ALL_EDGES, "row", 1, 2),
      "col",
      0,
      2,
    );
    expect(paneCardRadii("off", topRight)).toEqual([0, R, 0, 0]);
    const middle = childEdges(ALL_EDGES, "row", 1, 3);
    expect(paneCardRadii("off", middle)).toEqual([0, 0, 0, 0]);
  });
});
