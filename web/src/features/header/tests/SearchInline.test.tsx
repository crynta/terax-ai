import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { SearchInline } from "../SearchInline";

afterEach(cleanup);

it("leaves Enter and Escape to the input method during composition", () => {
  const target = {
    kind: "terminal" as const,
    setQuery: vi.fn(),
    clearQuery: vi.fn(),
    findNext: vi.fn(),
    focus: vi.fn(),
  };
  const view = render(() => <SearchInline compact={false} target={target} />);
  const input = view.getByLabelText("Search");
  fireEvent.input(input, { target: { value: "query" } });
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  fireEvent.keyDown(input, { key: "Escape", keyCode: 229 });
  expect(target.findNext).not.toHaveBeenCalled();
  expect(target.clearQuery).not.toHaveBeenCalled();
  expect(target.focus).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(target.findNext).toHaveBeenCalledExactlyOnceWith("query");
});
