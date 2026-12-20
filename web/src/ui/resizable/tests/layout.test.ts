import {
  normalize,
  percentage,
  resizeDivider,
  transfer,
} from "@/ui/resizable/layout";
import { expect, it } from "vitest";

const open = { min: 0, max: 100 };
const free = [open, open, open];
const collapsible = [
  { min: 40, max: 100, collapsed: 0 },
  open,
];

it("converts panel lengths against the group size", () => {
  expect(percentage(50, 1000)).toBe(5);
  expect(percentage("25%", 1000)).toBe(25);
  expect(percentage("250px", 1000)).toBe(25);
});

it("reports zero when a pixel length has no group to measure", () => {
  expect(percentage("250px", 0)).toBe(0);
  expect(percentage("0%", 0)).toBe(0);
});

it("keeps a layout that already fills the group", () => {
  expect(normalize([30, 70], free)).toEqual([30, 70]);
});

it("scales raw sizes to percentages", () => {
  expect(normalize([1, 3], free)).toEqual([25, 75]);
});

it("clamps to max and gives the remainder to the next panel", () => {
  expect(
    normalize(
      [80, 20],
      [
        { min: 0, max: 50 },
        { min: 0, max: 100 },
      ],
    ),
  ).toEqual([50, 50]);
});

it("lifts sizes below their minimum", () => {
  expect(
    normalize(
      [10, 90],
      [
        { min: 40, max: 100 },
        { min: 0, max: 100 },
      ],
    ),
  ).toEqual([40, 60]);
});

it("keeps a collapsed panel collapsed while the others fit", () => {
  expect(
    normalize(
      [0, 50, 50],
      [{ min: 40, max: 100, collapsed: 0 }, open, open],
    ),
  ).toEqual([0, 50, 50]);
});

it("expands a collapsed panel when the group cannot fill otherwise", () => {
  expect(
    normalize(
      [0, 100],
      [
        { min: 40, max: 50, collapsed: 20 },
        { min: 30, max: 60 },
      ],
    ),
  ).toEqual([40, 60]);
});

it("returns a valid best effort when a collapse gap makes 100 unreachable", () => {
  expect(
    normalize(
      [50, 50],
      [
        { min: 58, max: 85, collapsed: 16 },
        { min: 68, max: 81 },
      ],
    ),
  ).toEqual([16, 81]);
});

it("moves size between panels", () => {
  expect(transfer([50, 50], free, [0], [1], 10)).toEqual([60, 40]);
  expect(transfer([50, 50], free, [0], [1], -10)).toEqual([40, 60]);
});

it("stops a transfer at the destination minimum", () => {
  expect(transfer([50, 10], free, [0], [1], 20)).toEqual([60, 0]);
});

it("leaves the layout alone when the destination cannot shrink", () => {
  expect(transfer([50, 0], free, [0], [1], 10)).toEqual([50, 0]);
});

it("spreads a transfer over several destination panels", () => {
  expect(transfer([40, 30, 30], free, [0], [1, 2], 40)).toEqual([80, 0, 20]);
});

it("stays collapsed until the transfer crosses the midpoint", () => {
  expect(transfer([0, 100], collapsible, [0], [1], 10)).toEqual([0, 100]);
  expect(transfer([0, 100], collapsible, [0], [1], 25)).toEqual([40, 60]);
});

it("moves the nearest neighbour with the divider", () => {
  expect(resizeDivider([50, 50], free, 1, 10)).toEqual([60, 40]);
  expect(resizeDivider([50, 50], free, 1, -10)).toEqual([40, 60]);
});

it("leaves the layout alone when the panels before the divider cannot grow", () => {
  expect(
    resizeDivider(
      [30, 100, 50],
      [
        { min: 0, max: 30 },
        { min: 0, max: 100 },
        { min: 0, max: 100 },
      ],
      2,
      20,
    ),
  ).toEqual([30, 100, 50]);
});

it("collapses the shrinking panel past the midpoint", () => {
  expect(
    resizeDivider(
      [30, 70],
      [{ min: 20, max: 100, collapsed: 0 }, open],
      1,
      -25,
    ),
  ).toEqual([0, 100]);
});

it("expands a collapsed panel from the keyboard", () => {
  expect(resizeDivider([0, 100], collapsible, 1, 5, true)).toEqual([40, 60]);
});

it("collapses a panel at its minimum from the keyboard", () => {
  expect(resizeDivider([40, 60], collapsible, 1, -5, true)).toEqual([0, 100]);
});

it("ignores a zero delta", () => {
  expect(resizeDivider([50, 50], free, 1, 0)).toEqual([50, 50]);
});
