import { expect, it } from "vitest";
import { changedTerminalText } from "../../../ghostty/core/accessibleTerminalText";

it("announces appended output without repeating existing lines", () => {
  expect(changedTerminalText("first\nsecond", "first\nsecond\nthird")).toBe(
    "\nthird",
  );
  expect(changedTerminalText("first\nsecond", "second\nthird")).toBe("third");
  expect(changedTerminalText("same", "same")).toBe("");
});
it("bounds announcements during full-screen redraws", () => {
  expect(
    changedTerminalText("old", "new".repeat(10_000)).length,
  ).toBeLessThanOrEqual(2048);
});
it("announces the newest appended output when an update exceeds the limit", () => {
  const next = `prompt${"old output\n".repeat(500)}finished`;
  expect(changedTerminalText("prompt", next)).toBe(next.slice(-2048));
});
it("keeps announcements on whole code points", () => {
  expect(changedTerminalText("a\u{1F600}", "a\u{1F601}")).toBe("\u{1F601}");
  expect(
    changedTerminalText("", `${"x".repeat(5)}\u{1F600}${"y".repeat(2047)}`),
  ).toBe("y".repeat(2047));
  const tail = "y".repeat(2047);
  expect(changedTerminalText("first", `first\u{1F600}${tail}`)).toBe(tail);
  expect(changedTerminalText("a\nb", `b\n\u{1F600}${tail}`)).toBe(tail);
});
