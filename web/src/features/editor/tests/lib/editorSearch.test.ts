import {
  getSearchQuery,
  SearchQuery,
  search,
  setSearchQuery,
} from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { createEditorSearch } from "../../lib/editorSearch";

let view: EditorView;
function setup(doc: string) {
  const { target, extension } = createEditorSearch(() => view);
  view = new EditorView({ doc, extensions: [search(), extension] });
  return target;
}
afterEach(() => {
  view.destroy();
  vi.restoreAllMocks();
});

it("tracks the selected match, updates on edits and reuses the index for navigation", () => {
  const target = setup("one TWO two");
  expect(target.matches()).toBeUndefined();
  target.setQuery("two");
  flush();
  expect(target.matches()).toMatchObject({
    query: "two",
    current: 1,
    total: 2,
  });
  const scans = vi.spyOn(getSearchQuery(view.state), "getCursor");
  target.findNext("two");
  flush();
  expect(target.matches()?.current).toBe(2);
  target.findPrevious("two");
  flush();
  expect(target.matches()?.current).toBe(1);
  view.dispatch({ selection: { anchor: 0 } });
  flush();
  expect(target.matches()?.current).toBe(0);
  expect(scans).not.toHaveBeenCalled();
  view.dispatch({ changes: { from: 0, insert: "two " } });
  flush();
  expect(target.matches()?.total).toBe(3);
  expect(scans).toHaveBeenCalledOnce();
  target.clearQuery();
  flush();
  expect(target.matches()).toBeUndefined();
});

it("counts overlapping results selected by reverse navigation", () => {
  const target = setup("aaa");
  target.setQuery("aa");
  flush();
  expect(view.state.selection.main).toMatchObject({ from: 0, to: 2 });
  expect(target.matches()).toMatchObject({ current: 1, total: 2 });
  target.findPrevious("aa");
  flush();
  expect(view.state.selection.main).toMatchObject({ from: 1, to: 3 });
  expect(target.matches()).toMatchObject({ current: 2, total: 2 });
  view.dispatch({ selection: { anchor: 3 } });
  target.findPrevious("aa");
  flush();
  expect(target.matches()).toMatchObject({ current: 2, total: 2 });
});

it.each([
  { search: "Foo", caseSensitive: true, wholeWord: true },
  { search: "F[o]+", regexp: true, caseSensitive: true, wholeWord: true },
])("keeps the editor's options for the same query $search", (config) => {
  const target = setup("foo Foobar Foo");
  target.setQuery(config.search);
  const native = new SearchQuery({ ...config, replace: "New" });
  view.dispatch({
    effects: setSearchQuery.of(native),
    selection: { anchor: 0 },
  });
  flush();
  expect(target.matches()).toBeUndefined();
  target.findNext(config.search);
  flush();
  expect(getSearchQuery(view.state)).toBe(native);
  expect(view.state.selection.main).toMatchObject({ from: 11, to: 14 });
  expect(target.matches()).toMatchObject({ current: 1, total: 1 });
  target.clearQuery();
  flush();
  expect(target.matches()).toBeUndefined();
  expect(getSearchQuery(view.state)).toBe(native);
});

it("drops a completed miss when the editor's own search takes over", () => {
  const target = setup("output");
  target.setQuery("other");
  flush();
  expect(target.matches()).toMatchObject({ current: 0, total: 0 });
  view.dispatch({
    effects: setSearchQuery.of(new SearchQuery({ search: "output" })),
  });
  flush();
  expect(target.matches()).toBeUndefined();
  target.clearQuery();
  expect(getSearchQuery(view.state).search).toBe("output");
});

it.each([1000, 1001])(
  "distinguishes an exact count from a truncated one at %i hits",
  (length) => {
    const target = setup("x ".repeat(length));
    target.setQuery("x");
    flush();
    expect(target.matches()).toMatchObject({
      current: 1,
      total: 1000,
      truncated: length > 1000,
    });
  },
);

it("drops a stale position outside the index and restores it after an edit", () => {
  const target = setup("x ".repeat(1001));
  target.setQuery("x");
  target.findPrevious("x");
  flush();
  expect(view.state.selection.main.from).toBe(2000);
  expect(target.matches()).toMatchObject({
    current: 0,
    total: 1000,
    truncated: true,
  });
  view.dispatch({ changes: { from: 0, to: 2 } });
  flush();
  expect(target.matches()).toMatchObject({
    current: 1000,
    total: 1000,
    truncated: false,
  });
});

it("keeps navigation available without indexing oversized documents", () => {
  const target = setup(`one two${" ".repeat(64 * 1024)}`);
  const scans = vi.spyOn(SearchQuery.prototype, "getCursor");
  target.setQuery("two");
  flush();
  expect(view.state.selection.main.from).toBe(4);
  expect(target.matches()).toBeUndefined();
  expect(scans).not.toHaveBeenCalled();
  view.dispatch({ changes: { from: 7, to: view.state.doc.length } });
  flush();
  expect(target.matches()).toMatchObject({ current: 1, total: 1 });
  view.dispatch({ changes: { from: 7, insert: " ".repeat(64 * 1024) } });
  flush();
  expect(target.matches()).toBeUndefined();
  target.clearQuery();
  expect(getSearchQuery(view.state).search).toBe("");
});
