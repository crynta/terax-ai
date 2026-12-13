import { describe, expect, it } from "vitest";
import {
  ACTIVITY_MAX_IDS,
  activityEvents,
  activityRequests,
} from "./subagentLiveness";

describe("activityRequests", () => {
  it("asks per pane in chunks the native side accepts", () => {
    const ids = Array.from({ length: ACTIVITY_MAX_IDS + 2 }, (_, i) => `s${i}`);
    expect(
      activityRequests([
        { ptyId: 1, paneId: 10, ids },
        { ptyId: 2, paneId: null, ids: ["x"] },
      ]),
    ).toEqual([
      { ptyId: 1, pane: 10, ids: ids.slice(0, ACTIVITY_MAX_IDS) },
      { ptyId: 1, pane: 10, ids: ids.slice(ACTIVITY_MAX_IDS) },
    ]);
  });
});

describe("activityEvents", () => {
  const request = { ptyId: 3, pane: 30, ids: ["a", "b", "c"] };

  it("records only write times of ids that were asked about", () => {
    expect(activityEvents(request, { a: 500, b: null, z: 700 }, 1_000)).toEqual(
      [{ type: "subagent-activity", ptyId: 3, id: "a", at: 500 }],
    );
  });

  it("never dates a write after now", () => {
    expect(activityEvents(request, { c: 5_000 }, 1_000)).toEqual([
      { type: "subagent-activity", ptyId: 3, id: "c", at: 1_000 },
    ]);
  });

  it("drops malformed replies and values", () => {
    expect(activityEvents(request, null, 1_000)).toEqual([]);
    expect(activityEvents(request, "x", 1_000)).toEqual([]);
    expect(
      activityEvents(request, { a: "5", b: Number.NaN, c: {} }, 1_000),
    ).toEqual([]);
  });
});
