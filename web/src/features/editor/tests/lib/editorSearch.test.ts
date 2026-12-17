import {
  getSearchQuery,
  SearchCursor,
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
  const listener = EditorView.updateListener.of((update) =>
    session.update(update),
  );
  view = new EditorView({ doc, extensions: [search(), listener] });
  const session = createEditorSearch(view);
  return session;
}
afterEach(() => {
  view.destroy();
  vi.restoreAllMocks();
});

it("tracks the selected match, updates on edits and reuses the index for navigation", () => {
  const target = setup("one TWO two");
  expect(target.matches()).toBeUndefined();
  target.change({ search: "two" });
  flush();
  expect(target.matches()).toMatchObject({
    query: "two",
    current: 1,
    total: 2,
  });
  const scans = vi.spyOn(getSearchQuery(view.state), "getCursor");
  target.navigate(false);
  flush();
  expect(target.matches()?.current).toBe(2);
  target.navigate(true);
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
  target.change({ search: "" });
  flush();
  expect(target.matches()).toBeUndefined();
});

it("moves past zero-width regex matches in both directions", () => {
  const target = setup("one one");
  target.change({ search: "(?=one)", regexp: true });
  flush();
  expect(target.matches()).toMatchObject({ current: 1, total: 2 });
  target.navigate(false);
  expect(view.state.selection.main).toMatchObject({ from: 4, to: 4 });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({ from: 0, to: 0 });
});

it("counts overlapping results selected by reverse navigation", () => {
  const target = setup("aaa");
  target.change({ search: "aa" });
  flush();
  expect(view.state.selection.main).toMatchObject({ from: 0, to: 2 });
  expect(target.matches()).toMatchObject({ current: 1, total: 2 });
  target.navigate(true);
  flush();
  expect(view.state.selection.main).toMatchObject({ from: 1, to: 3 });
  expect(target.matches()).toMatchObject({ current: 2, total: 2 });
  view.dispatch({ selection: { anchor: 3 } });
  target.navigate(true);
  flush();
  expect(target.matches()).toMatchObject({ current: 2, total: 2 });
});

it.each([
  { search: "Foo", caseSensitive: true, wholeWord: true },
  { search: "F[o]+", regexp: true, caseSensitive: true, wholeWord: true },
])("follows external changes to the editor options for $search", (config) => {
  const target = setup("foo Foobar Foo");
  target.change({ search: config.search });
  const native = new SearchQuery({ ...config, replace: "New" });
  view.dispatch({
    effects: setSearchQuery.of(native),
    selection: { anchor: 0 },
  });
  flush();
  expect(target.query()).toBe(native);
  expect(target.matches()).toMatchObject({ current: 0, total: 1 });
  target.navigate(false);
  flush();
  expect(getSearchQuery(view.state)).toBe(native);
  expect(view.state.selection.main).toMatchObject({ from: 11, to: 14 });
  expect(target.matches()).toMatchObject({ current: 1, total: 1 });
  target.change({ search: "" });
  flush();
  expect(target.matches()).toBeUndefined();
  expect(getSearchQuery(view.state).search).toBe("");
  expect(getSearchQuery(view.state).caseSensitive).toBe(true);
});

it("updates a completed miss when a command changes the query", () => {
  const target = setup("output");
  target.change({ search: "other" });
  flush();
  expect(target.matches()).toMatchObject({ current: 0, total: 0 });
  view.dispatch({
    effects: setSearchQuery.of(new SearchQuery({ search: "output" })),
  });
  flush();
  expect(target.matches()).toMatchObject({
    query: "output",
    current: 0,
    total: 1,
  });
});

it.each([1000, 1001])(
  "distinguishes an exact count from a truncated one at %i hits",
  (length) => {
    const target = setup("x ".repeat(length));
    target.change({ search: "x" });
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
  target.change({ search: "x" });
  target.navigate(true);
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
  target.change({ search: "two" });
  flush();
  expect(view.state.selection.main.from).toBe(0);
  expect(target.matches()).toBeUndefined();
  expect(scans).not.toHaveBeenCalled();
  target.navigate(false);
  expect(view.state.selection.main.from).toBe(4);
  view.dispatch({ changes: { from: 7, to: view.state.doc.length } });
  flush();
  expect(target.matches()).toMatchObject({ current: 1, total: 1 });
  view.dispatch({ changes: { from: 7, insert: " ".repeat(64 * 1024) } });
  flush();
  expect(target.matches()).toBeUndefined();
  target.change({ search: "" });
  expect(getSearchQuery(view.state).search).toBe("");
});

it("never scans a large miss on input, and reports a miss only after explicit navigation", () => {
  const target = setup("line\n".repeat(15000));
  const scans = vi.spyOn(SearchQuery.prototype, "getCursor");
  for (const search of ["x", "xy", "xyz"]) target.change({ search });
  flush();
  expect(target.matches()).toBeUndefined();
  expect(scans).not.toHaveBeenCalled();
  const nativeScan = vi.spyOn(SearchCursor.prototype, "nextOverlapping");
  target.navigate(false);
  flush();
  expect(target.matches()).toEqual({ query: "xyz", current: 0, total: 0 });
  expect(nativeScan).not.toHaveBeenCalled();
  view.dispatch({ changes: { from: 0, insert: "xyz" } });
  flush();
  expect(target.matches()).toBeUndefined();
  target.navigate(false);
  expect(view.state.selection.main).toMatchObject({ from: 0, to: 3 });
});

it.each([
  { doc: "NEEDLE", search: "needle" },
  { doc: "ﬁle", search: "file" },
  { doc: "éclair", search: "écla" },
  { doc: "one\ntwo", search: "one\\ntwo" },
  { doc: "line22", search: "line\\d+", regexp: true },
])(
  "keeps CodeMirror's matching semantics for $search in a large document",
  ({ doc, ...query }) => {
    const pad = "line\n".repeat(14000);
    const target = setup(pad + doc);
    target.change(query);
    target.navigate(false);
    expect(view.state.selection.main.from).toBe(pad.length);
    expect(view.state.selection.main.empty).toBe(false);
  },
);

it("applies a query and its first selection together and reindexes once per edit", () => {
  const target = setup("abc abc abc");
  const dispatch = vi.spyOn(view, "dispatch");
  const scans = vi.spyOn(SearchQuery.prototype, "getCursor");
  target.change({ search: "ab" });
  expect(dispatch).toHaveBeenCalledOnce();
  target.change({ search: "ab" });
  expect(scans).toHaveBeenCalledOnce();
  target.replace("X", false);
  expect(scans).toHaveBeenCalledTimes(2);
  expect(view.state.doc.toString()).toBe("Xc abc abc");
});
