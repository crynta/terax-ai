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
  for (const composition of [{ isComposing: true }, { keyCode: 229 }]) {
    for (const key of ["Enter", "Escape"]) {
      expect(fireEvent.keyDown(input, { key, ...composition })).toBe(true);
    }
  }
  expect(target.findNext).not.toHaveBeenCalled();
  expect(target.clearQuery).not.toHaveBeenCalled();
  expect(target.focus).not.toHaveBeenCalled();
  expect(fireEvent.keyDown(input, { key: "Enter" })).toBe(false);
  expect(target.findNext).toHaveBeenCalledExactlyOnceWith("query");
  expect(fireEvent.keyDown(input, { key: "Escape" })).toBe(false);
  expect(target.clearQuery).toHaveBeenCalledTimes(1);
  expect(target.focus).toHaveBeenCalledTimes(1);
});

it("writes only a short shortcut into the field", () => {
  const target = { kind: "terminal" as const, clearQuery: vi.fn() } as never;
  for (const [shortcut, text] of [
    ["⌘F", "Search (⌘F)"],
    ["Ctrl+Shift+F", "Search"],
  ]) {
    const view = render(() => (
      <SearchInline compact={false} target={target} shortcut={shortcut} />
    ));
    const input = view.getByLabelText<HTMLInputElement>(`Search (${shortcut})`);
    expect(input.placeholder).toBe(text);
    expect(input.title).toBe(`Search (${shortcut})`);
    view.unmount();
  }
});
