import type {
  PaneSearchTarget,
  SearchResult,
  SearchTarget,
} from "@/core/searchTarget";
import { createPaneFind } from "@/features/search/paneFind";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeAll, expect, it, vi } from "vitest";

beforeAll(() => import("../FindBar"));

afterEach(cleanup);

function setup(kind: PaneSearchTarget["kind"] = "terminal") {
  const [matches, setMatches] = createSignal<SearchResult>();
  const source = {
    kind,
    matches,
    setQuery: vi.fn(),
    navigate: kind === "terminal" ? vi.fn() : undefined,
    focus: vi.fn(),
  };
  const [target, setTarget] = createSignal<SearchTarget | undefined>(source);
  const ui = render(() => {
    const find = createPaneFind(target);
    return (
      <>
        <button type="button" onClick={find.open}>
          Search
        </button>
        <find.Panel />
      </>
    );
  });
  const open = async () => {
    fireEvent.click(ui.getByText("Search"));
    return ui.findByRole<HTMLInputElement>("textbox", { name: "Find" });
  };
  return { ui, source, setTarget, setMatches, open };
}

it("submits a composed query once and ignores stale counts and IME keys", async () => {
  const { ui, source, setMatches, open } = setup();
  const input = await open();
  expect(document.activeElement).toBe(input);
  expect(input.autocomplete).toBe("off");
  const status = () => ui.getByRole("status").textContent;
  fireEvent.compositionStart(input);
  fireEvent.input(input, { target: { value: "gi" }, isComposing: true });
  expect(source.setQuery).not.toHaveBeenCalled();
  input.value = "git";
  input.dispatchEvent(
    new CompositionEvent("compositionend", { bubbles: true }),
  );
  input.dispatchEvent(new InputEvent("input", { bubbles: true }));
  flush();
  expect(source.setQuery).toHaveBeenCalledExactlyOnceWith("git");
  setMatches({ query: "gi", current: 1, total: 3 });
  flush();
  expect(status()).toBe("Searching…");
  for (const composition of [{ isComposing: true }, { keyCode: 229 }]) {
    for (const key of ["Enter", "Escape"]) {
      expect(fireEvent.keyDown(input, { key, ...composition })).toBe(true);
    }
  }
  expect(source.navigate).not.toHaveBeenCalled();
  expect(source.setQuery).toHaveBeenCalledOnce();
  setMatches({ query: "git", current: 2, total: 3 });
  flush();
  expect(status()).toBe("2 of 3");
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  expect(source.navigate?.mock.calls).toEqual([[false], [true]]);
  fireEvent.click(ui.getByRole("button", { name: "Next match" }));
  fireEvent.click(ui.getByRole("button", { name: "Previous match" }));
  expect(source.navigate?.mock.calls).toEqual([
    [false],
    [true],
    [false],
    [true],
  ]);
  setMatches({ query: "git", current: 1111111, total: 2222222 });
  flush();
  expect(status()).toBe("1111111 of 2222222");
  setMatches({ query: "git", current: 0, total: 0 });
  flush();
  expect(status()).toBe("No matches");
  expect(
    ui.getByRole<HTMLButtonElement>("button", { name: "Next match" }).disabled,
  ).toBe(true);
  fireEvent.keyDown(input, { key: "Enter" });
  expect(source.navigate).toHaveBeenCalledTimes(4);
  fireEvent.click(ui.getByRole("button", { name: "Clear search" }));
  flush();
  expect(input.value).toBe("");
  expect(document.activeElement).toBe(input);
  expect(status()).toBe("");
  fireEvent.click(ui.getByRole("button", { name: "Close search" }));
  flush();
  expect(ui.container.querySelector("search")).toBeNull();
  expect(source.setQuery.mock.calls).toEqual([["git"], [""]]);
  expect(source.focus).toHaveBeenCalledOnce();
});

it("cleans up the outgoing target without stealing focus or reusing its query", async () => {
  const { ui, source, setTarget, setMatches, open } = setup();
  const input = await open();
  fireEvent.input(input, { target: { value: "old" } });
  flush();
  const next = { ...source, setQuery: vi.fn(), focus: vi.fn() };
  setTarget(next);
  flush();
  expect(ui.container.querySelector("search")).toBeNull();
  expect(source.setQuery.mock.calls).toEqual([["old"], [""]]);
  expect(source.focus).not.toHaveBeenCalled();
  setMatches({ query: "old", current: 1, total: 5 });
  const fresh = await open();
  expect(fresh.value).toBe("");
  expect(ui.getByRole("status").textContent).toBe("");
  fireEvent.input(fresh, { target: { value: "new" } });
  fireEvent.keyDown(fresh, { key: "Escape" });
  flush();
  expect(next.setQuery.mock.calls).toEqual([["new"], [""]]);
  expect(next.focus).toHaveBeenCalledOnce();
});

it("keeps Enter available after a failed terminal search and clears the error on a new query", async () => {
  const { ui, source, open, setMatches } = setup();
  const input = await open();
  fireEvent.input(input, { target: { value: "git" } });
  setMatches({ query: "git", failed: true });
  flush();
  expect(ui.getByRole("status").textContent).toBe("Failed. Enter to retry");
  fireEvent.keyDown(input, { key: "Enter" });
  expect(source.navigate).toHaveBeenCalledExactlyOnceWith(false);
  fireEvent.input(input, { target: { value: "github" } });
  flush();
  expect(ui.getByRole("status").textContent).toBe("Searching…");
});

it("only shows filtering controls for Git history", async () => {
  const { ui, source, open, setMatches } = setup("git-history");
  const input = await open();
  expect(ui.getByLabelText("Filter commits")).toBeTruthy();
  expect(ui.queryByRole("button", { name: "Next match" })).toBeNull();
  expect(ui.queryByRole("button", { name: "Toggle replace" })).toBeNull();
  fireEvent.input(input, { target: { value: " f " } });
  flush();
  expect(ui.getByRole("status").textContent).toBe("Type 2 characters");
  fireEvent.input(input, { target: { value: "fix" } });
  expect(source.setQuery).toHaveBeenCalledWith("fix");
  setMatches({ query: "fix", current: 0, total: 3 });
  flush();
  expect(ui.getByRole("status").textContent).toBe("3 matches");
  fireEvent.keyDown(input, { key: "Escape" });
  expect(source.focus).toHaveBeenCalledOnce();
});
