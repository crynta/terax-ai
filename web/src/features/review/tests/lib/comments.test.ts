import { expect, it } from "vitest";
import {
  asPrompt,
  follow,
  quoteOf,
  type ReviewComment,
} from "../../lib/comments";
import { patch } from "../data";

const comment = (extra: Partial<ReviewComment> = {}): ReviewComment => ({
  id: "1",
  path: "a.ts",
  side: "new",
  start: 11,
  end: 12,
  quote: ["two", "three"],
  text: "Why?",
  ...extra,
});
const lines = (at: number, ...more: string[]) =>
  patch("a.ts", [at, at, " one", "+two", "+three", ...more]).hunks;

it("keeps a comment whose lines did not change", () => {
  const written = comment();
  expect(follow(written, lines(10, "+later"))).toBe(written);
});

it("moves with lines that moved", () => {
  expect(follow(comment(), lines(30))).toMatchObject({
    start: 31,
    end: 32,
    stale: false,
  });
});

it("does not guess between two places, or when the lines are gone", () => {
  expect(follow(comment(), lines(30, "+two", "+three")).stale).toBe(true);
  expect(
    follow(comment(), patch("a.ts", [10, 10, "+two", "+four"]).hunks).stale,
  ).toBe(true);
  expect(follow(comment({ quote: [""], end: 11 }), lines(30, "+")).stale).toBe(
    true,
  );
});

it("does not join lines across a gap", () => {
  const { hunks } = patch("a.ts", [1, 1, "+two"], [50, 50, "+three"]);
  expect(follow(comment(), hunks).stale).toBe(true);
});

it("reads removed lines from the old side", () => {
  const { hunks } = patch("a.ts", [5, 5, "-gone", "+here"]);
  expect(quoteOf(hunks, "old", 5, 5)).toEqual(["gone"]);
  expect(quoteOf(hunks, "new", 5, 5)).toEqual(["here"]);
});

it("writes plain text an agent can act on", () => {
  expect(
    asPrompt([
      comment(),
      comment({
        id: "2",
        side: "old",
        start: 4,
        end: 4,
        quote: ["", "  gone"],
        text: " Keep this. ",
        stale: true,
      }),
    ]),
  ).toBe(`2 review comments on your changes:

a.ts, lines 11 to 12
> two
> three

Why?

a.ts, removed line 4, moved or gone since
>
>   gone

Keep this.`);
});
