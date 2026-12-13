import { describe, expect, it } from "vitest";
import {
  RAIL_CARD_MIN_PX,
  RAIL_GAP_PX,
  type RailSub,
  railCapacity,
  railLayout,
  railOrder,
  retainRails,
  useSubagentRail,
} from "@/modules/terminal/lib/subagentRail";

const sub = (
  id: string,
  state: RailSub["state"],
  startedAt: number,
  endedAt: number | null = null,
): RailSub => ({ id, type: `t-${id}`, state, startedAt, endedAt });

describe("railOrder", () => {
  it("puts running sub-agents first, oldest first, then finished, newest first", () => {
    const order = railOrder({
      a: sub("a", "done", 1, 10),
      b: sub("b", "running", 5),
      c: sub("c", "running", 2),
      d: sub("d", "done", 3, 20),
    });
    expect(order.map((s) => s.id)).toEqual(["c", "b", "d", "a"]);
  });
});

describe("railCapacity", () => {
  const cards = (n: number) => n * RAIL_CARD_MIN_PX + (n - 1) * RAIL_GAP_PX;

  it("shows every sub-agent when they fit, at most four cards", () => {
    expect(railCapacity(cards(4), 3)).toBe(3);
    expect(railCapacity(5000, 4)).toBe(4);
    expect(railCapacity(0, 0)).toBe(0);
  });

  it("keeps room for the list when they do not all fit, and always one card", () => {
    expect(railCapacity(cards(4), 15)).toBeLessThan(4);
    expect(railCapacity(cards(4), 15)).toBeGreaterThanOrEqual(1);
    expect(railCapacity(100, 15)).toBe(1);
  });
});

describe("railLayout", () => {
  const subs = ["a", "b", "c", "d", "e"].map((id, i) => sub(id, "running", i));

  it("fills cards in rail order and lists the rest", () => {
    const { cards, overflow } = railLayout(subs, 2, []);
    expect(cards.map((s) => s.id)).toEqual(["a", "b"]);
    expect(overflow.map((s) => s.id)).toEqual(["c", "d", "e"]);
  });

  it("gives picked sub-agents a card first but keeps rail order on screen", () => {
    const { cards, overflow } = railLayout(subs, 2, ["e", "gone", "c"]);
    expect(cards.map((s) => s.id)).toEqual(["c", "e"]);
    expect(overflow.map((s) => s.id)).toEqual(["a", "b", "d"]);
  });
});

describe("retainRails", () => {
  it("forgets the rail of panes no longer kept, keeping the rest as is", () => {
    const state = {
      open: { 1: true as const, 2: true as const },
      focus: { 2: "a" },
      picked: { 1: ["b"], 3: ["c"] },
    };
    const next = retainRails(state, (leaf) => leaf === 1);
    expect(next).toEqual({
      open: { 1: true },
      focus: {},
      picked: { 1: ["b"] },
    });
    expect(retainRails(state, () => true).open).toBe(state.open);
  });

  it("does not reopen a rail by itself once its batch was cleared", () => {
    useSubagentRail.setState({ open: {}, focus: {}, picked: {} });
    useSubagentRail.getState().show(7, "a");
    useSubagentRail.getState().retain(() => false);
    expect(useSubagentRail.getState().open[7]).toBeUndefined();
    expect(useSubagentRail.getState().focus[7]).toBeUndefined();
    const before = useSubagentRail.getState();
    useSubagentRail.getState().retain(() => false);
    expect(useSubagentRail.getState()).toBe(before);
  });
});
