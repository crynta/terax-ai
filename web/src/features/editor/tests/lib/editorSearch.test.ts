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

it.each([
  { search: "^", first: 0, last: 72_000 },
  { search: "$", first: 3, last: 72_000 },
  { search: "(?=abc)", first: 0, last: 71_996 },
  { search: "(?<=abc)", first: 3, last: 71_999 },
])(
  "steps through $search on long documents and wraps in reverse",
  ({ search, first, last }) => {
    const target = setup("abc\n".repeat(18_000));
    target.change({ search, regexp: true });
    for (const [backwards, at] of [
      [false, first],
      [false, first + 4],
      [true, first],
      [true, last],
      [false, first],
    ] as const) {
      target.navigate(backwards);
      flush();
      expect(view.state.selection.main).toMatchObject({ from: at, to: at });
    }
  },
);

it.each([
  { search: "$", from: 3 },
  { search: "\\b", from: 4 },
  { search: "(?=abc)", from: 4 },
])(
  "keeps the rest of the line in view for a first reverse search for $search",
  ({ search, from }) => {
    const target = setup("abc\n".repeat(18_000));
    view.dispatch({ selection: { anchor: 5 } });
    target.change({ search, regexp: true });
    target.navigate(true);
    expect(view.state.selection.main).toMatchObject({ from, to: from });
  },
);

it("does not turn a selected word into a line ending when going backwards", () => {
  const target = setup("abc\n".repeat(18_000));
  target.change({ search: "abc|$", regexp: true });
  target.navigate(false);
  expect(view.state.selection.main).toMatchObject({ from: 0, to: 3 });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({ from: 72_000, to: 72_000 });
});

it.each(["x[\\s\\S]*z|y", "x[^@]*z|y", "x(?:\\n[ay])*\\nz|y"])(
  "keeps the complete preceding match for %s across a search window",
  (search) => {
    const block = `x\n${"a\n".repeat(749)}y\n${"a\n".repeat(149)}z`;
    const tail = `\n${" ".repeat(65_536)}`;
    const target = setup(block + tail);
    view.dispatch({ selection: { anchor: 2_000 } });
    target.change({ search, regexp: true });
    target.navigate(true);
    expect(view.state.selection.main).toMatchObject({
      from: 0,
      to: block.length,
    });
    target.replace("result", false);
    expect(view.state.doc.toString()).toBe(`result${tail}`);
  },
);

it.each([false, true])(
  "replaces the full multiline match past an early alternative (all = %s)",
  (all) => {
    const block = `x\n${"a\n".repeat(749)}y\n${"a\n".repeat(1_750)}z`;
    const tail = `\n${" ".repeat(65_536)}`;
    const target = setup(block + tail);
    target.change({ search: "(x)[\\s\\S]*(z)|y", regexp: true });
    target.navigate(false);
    target.replace("$1-$2", all);
    expect(view.state.doc.sliceString(0, 4)).toBe("x-z\n");
    expect(view.state.doc.length).toBe(3 + tail.length);
  },
);

it("counts a greedy multiline expression through its final delimiter", () => {
  const block = `x\nz\n${"a\n".repeat(3_000)}z`;
  const target = setup(block);
  target.change({ search: "x[\\s\\S]*z", regexp: true });
  expect(view.state.selection.main).toMatchObject({
    from: 0,
    to: block.length,
  });
});

it("wraps to a whole multiline match when it starts before the last window", () => {
  const prefix = `${" ".repeat(65_536)}\n`;
  const block = `x\n${"a\n".repeat(800)}y\nz`;
  const target = setup(prefix + block);
  target.change({ search: "x[\\s\\S]*z|y", regexp: true });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({
    from: prefix.length,
    to: prefix.length + block.length,
  });
});

it("does not end a whole word at the caret when searching backwards", () => {
  const target = setup("abcde abc\n".repeat(7_000));
  view.dispatch({ selection: { anchor: 3 } });
  target.change({ search: "abc", wholeWord: true });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({ from: 69_996, to: 69_999 });
});

it("keeps scanning past a partial word before a multiline replacement", () => {
  const target = setup("notabc d abc d\nabc\nd");
  target.change({ search: "abc\\sd", regexp: true, wholeWord: true });
  flush();
  expect(target.matches()?.total).toBe(2);
  expect(view.state.selection.main).toMatchObject({ from: 9, to: 14 });
  target.replace("ok", true);
  expect(view.state.doc.toString()).toBe("notabc d ok\nok");
});

it("includes empty multiline matches at the start and after a surrogate pair", () => {
  const target = setup("a b😀a\nb");
  target.change({ search: "(?=a\\sb)", regexp: true });
  flush();
  expect(target.matches()?.total).toBe(2);
  expect(view.state.selection.main).toMatchObject({ from: 0, to: 0 });
  target.navigate(false);
  expect(view.state.selection.main).toMatchObject({ from: 5, to: 5 });
  target.replace("_", true);
  expect(view.state.doc.toString()).toBe("_a b😀_a\nb");
});

it("reuses recent reverse matches until the document or expression changes", () => {
  const target = setup("a b\n".repeat(18_000));
  view.dispatch({ selection: { anchor: view.state.doc.length } });
  target.change({ search: "a\\sb", regexp: true });
  const scans = vi.spyOn(getSearchQuery(view.state), "getCursor");
  target.navigate(true);
  expect(view.state.selection.main.from).toBe(71_996);
  target.navigate(true);
  expect(view.state.selection.main.from).toBe(71_992);
  expect(scans).toHaveBeenCalledOnce();

  view.dispatch({ changes: { from: 71_988, to: 71_989, insert: "x" } });
  target.navigate(true);
  expect(view.state.selection.main.from).toBe(71_984);
  target.change({ search: "b\\na" });
  target.navigate(true);
  expect(view.state.selection.main.from).toBe(71_978);
});

it("restarts reverse search at the beginning of a manual selection", () => {
  const target = setup("a b\n".repeat(18_000));
  view.dispatch({ selection: { anchor: view.state.doc.length } });
  target.change({ search: "a\\sb", regexp: true });
  target.navigate(true);
  view.dispatch({ selection: { anchor: 2_180, head: 2_154 } });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({ from: 2_148, to: 2_151 });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({ from: 2_144, to: 2_147 });
});

it("keeps regex groups aligned when wrapping on a long line", () => {
  const target = setup("x".repeat(65_539));
  target.change({ search: ".{3}", regexp: true });
  target.navigate(true);
  expect(view.state.selection.main).toMatchObject({ from: 65_535, to: 65_538 });
});

it("keeps moving past the last counted empty match without splitting a surrogate pair", () => {
  const target = setup("🙂".repeat(1002));
  target.change({ search: "(?=🙂)", regexp: true });
  view.dispatch({ selection: { anchor: 1998 } });
  flush();
  for (const at of [2000, 2002, 0]) {
    target.navigate(false);
    flush();
    expect(view.state.selection.main).toMatchObject({ from: at, to: at });
  }
  target.navigate(true);
  expect(view.state.selection.main.from).toBe(2002);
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
  const target = setup(`// méthode\n${"line\n".repeat(15000)}`);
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
  { doc: "Key", search: "key" },
  { doc: "ＴＩＰ", search: "TIP", caseSensitive: true },
  { doc: "café", search: "cafe" },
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
