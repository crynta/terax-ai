import type { SearchMatches } from "@/core/searchTarget";
import {
  closeSearchPanel,
  findNext,
  findPrevious,
  getSearchQuery,
  replaceAll,
  replaceNext,
  SearchCursor,
  SearchQuery,
  selectMatches,
  setSearchQuery,
} from "@codemirror/search";
import type { EditorState } from "@codemirror/state";
import type { EditorView, ViewUpdate } from "@codemirror/view";
import { createSignal } from "solid-js";

// A miss scans the entire document synchronously. Bound the extra work on
// each keystroke independently of the number of matches, including on edits.
const MAX_INDEX_LENGTH = 64 * 1024;
const MAX_MATCHES = 1000;

function indexMatches(
  state: EditorState,
  query: SearchQuery,
  explicit = false,
) {
  if (!query.valid || (!explicit && state.doc.length > MAX_INDEX_LENGTH))
    return { query };
  const cursor = query.getCursor(state);
  // CodeMirror's reverse string search can land on the second "aa" in "aaa".
  const next = () =>
    cursor instanceof SearchCursor ? cursor.nextOverlapping() : cursor.next();
  const ranges: { from: number; to: number }[] = [];
  let match = next();
  while (!match.done && ranges.length < MAX_MATCHES) {
    const { from, to } = match.value;
    ranges.push({ from, to });
    match = next();
  }
  return { query, ranges, truncated: !match.done };
}

export function createEditorSearch(view: EditorView) {
  const [query, setQuery] = createSignal(getSearchQuery(view.state));
  const [matches, setMatches] = createSignal<SearchMatches>();
  const [readOnly, setReadOnly] = createSignal(view.state.readOnly);
  const [selectionLimited, setSelectionLimited] = createSignal(false);
  let index = indexMatches(view.state, getSearchQuery(view.state));

  let current = -1;

  function report(state: EditorState, selectionOnly = false) {
    const { ranges, query, truncated } = index;
    if (!ranges) {
      if (!selectionOnly) setMatches(undefined);
      return;
    }
    const { from, to } = state.selection.main;
    const position = ranges.findIndex((r) => r.from === from && r.to === to);
    if (selectionOnly && current === position) return;
    current = position;
    setMatches({
      query: query.search,
      current: current + 1,
      total: ranges.length,
      truncated,
    });
  }
  report(view.state);

  function update({ startState, state, docChanged, selectionSet }: ViewUpdate) {
    if (startState === state) return;
    const next = getSearchQuery(state);
    setReadOnly(state.readOnly);
    if (!docChanged && getSearchQuery(startState) === next) {
      if (selectionSet) report(state, true);
      return;
    }
    setSelectionLimited(false);
    if (docChanged || index.query !== next) index = indexMatches(state, next);
    setQuery(next);
    report(state);
  }

  function select(match?: { from: number; to: number }, query?: SearchQuery) {
    view.dispatch({
      effects: query && setSearchQuery.of(query),
      selection: match && { anchor: match.from, head: match.to },
      scrollIntoView: !!match,
      userEvent: "select.search",
    });
  }

  function change(patch: Partial<SearchQuery>) {
    const state = view.state;
    const previous = getSearchQuery(state);
    const next = new SearchQuery({ ...previous, ...patch });
    if (previous.eq(next)) return;
    const { from, empty } = state.selection.main;
    const selected =
      !empty && previous.valid && (!index.ranges || current >= 0);
    // Refine from the start of the active match in the same transaction.
    // Large files keep CodeMirror's viewport highlights until explicit navigation.
    index = indexMatches(state, next);
    const { ranges, truncated } = index;
    let match = ranges?.find((range) => range.from >= from);
    if (!match && truncated) {
      const cursor = next.getCursor(state, from).next();
      if (!cursor.done) match = cursor.value;
    }
    match ??= ranges?.[0];
    // Otherwise CodeMirror's selection highlighter keeps showing the old word.
    if (!match && selected) match = { from, to: from };
    select(match, next);
  }

  // On large files a native miss normalizes every code point synchronously.
  // Only rule out plain ASCII misses. CodeMirror still decides every hit,
  // including escaped text, Unicode equivalences and word boundaries.
  function canMatch() {
    const { query, ranges } = index;
    if (!query.valid) return false;
    if (ranges) return ranges.length > 0;
    if (query.regexp || /[\\\r\n]|\P{ASCII}/u.test(query.search)) return true;
    const fold = (text: string) =>
      query.caseSensitive ? text : text.toLowerCase();
    const term = fold(query.search);
    for (const line of view.state.doc.iterLines()) {
      if (/\P{ASCII}/u.test(line) || fold(line).includes(term)) return true;
    }
    setMatches({ query: query.search, current: 0, total: 0 });
    return false;
  }

  function navigate(backwards: boolean) {
    const { ranges, truncated, query } = index;
    if (!canMatch()) return;
    if (ranges && !truncated && current >= 0)
      return select(
        ranges[
          (current + (backwards ? -1 : 1) + ranges.length) % ranges.length
        ],
      );
    if (!(backwards ? findPrevious : findNext)(view) && !ranges)
      setMatches({ query: query.search, current: 0, total: 0 });
  }

  function replace(value: string, all: boolean) {
    const current = getSearchQuery(view.state);
    if (view.state.readOnly || !canMatch()) return;
    if (current.replace !== value) {
      // Changing only the replacement leaves the indexed matches intact.
      index.query = new SearchQuery({ ...current, replace: value });
      view.dispatch({ effects: setSearchQuery.of(index.query) });
    }
    if (!(all ? replaceAll : replaceNext)(view) && !index.ranges)
      setMatches({ query: current.search, current: 0, total: 0 });
  }

  function close() {
    closeSearchPanel(view);
    view.focus();
  }

  return {
    close,
    query,
    matches,
    readOnly,
    update,
    change,
    navigate,
    replace,
    selectionLimited,
    selectAll() {
      if (!canMatch()) return;
      // Navigation counts overlaps. Only CodeMirror knows whether the
      // non-overlapping selections fit its limit.
      if (selectMatches(view)) return close();
      // A failed command can also mean there were no matches.
      if (!index.ranges) {
        index = indexMatches(view.state, index.query, true);
        report(view.state);
      }
      setSelectionLimited(!!index.truncated);
    },
  };
}
