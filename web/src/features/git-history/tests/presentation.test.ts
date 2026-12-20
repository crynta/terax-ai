import { render } from "@solidjs/testing-library";
import { expect, it } from "vitest";
import { highlight } from "../presentation";

function marked(text: string, query: string) {
  const { container } = render(() => highlight(text, query));
  return {
    mark: container.querySelector("mark")?.textContent ?? null,
    text: container.textContent,
  };
}

it("marks the first case-insensitive match", () => {
  expect(marked("Fix the parser, then the tests", "THE")).toEqual({
    mark: "the",
    text: "Fix the parser, then the tests",
  });
});

it("keeps the mark aligned when lowercasing changes the text length", () => {
  expect(marked("\u0130stanbul release", "release")).toEqual({
    mark: "release",
    text: "\u0130stanbul release",
  });
});

it("leaves text without a match unmarked", () => {
  expect(marked("plain text", "zzz")).toEqual({
    mark: null,
    text: "plain text",
  });
});
