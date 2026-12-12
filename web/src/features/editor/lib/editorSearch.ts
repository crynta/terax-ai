import type { SearchMatches } from "@/core/searchTarget";
import {
  findNext,
  findPrevious,
  getSearchQuery,
  SearchCursor,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import type { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createSignal } from "solid-js";

// A miss scans the entire document synchronously. Bound the extra work on
// each keystroke independently of the number of matches, including on edits.
const MAX_INDEX_LENGTH = 64 * 1024;
const MAX_MATCHES = 1000;

function indexMatches(state: EditorState, query: SearchQuery) {
  const doc = state.doc;
  if (doc.length > MAX_INDEX_LENGTH) return { doc, query };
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
  return { doc, query, ranges, truncated: !match.done };
}

export function createEditorSearch(getView: () => EditorView | null) {
  const [matches, setMatches] = createSignal<SearchMatches>();
  let index: ReturnType<typeof indexMatches> | undefined;
  let headerQuery: SearchQuery | undefined;

  function reset() {
    index = undefined;
    headerQuery = undefined;
    setMatches(undefined);
  }

  function report(state: EditorState) {
    const query = getSearchQuery(state);
    if (!query.valid) return reset();
    if (index?.doc !== state.doc || index.query !== query)
      index = indexMatches(state, query);
    if (!index.ranges) return setMatches(undefined);
    const { from, to } = state.selection.main;
    const current =
      index.ranges.findIndex((r) => r.from === from && r.to === to) + 1;
    const total = index.ranges.length;
    const truncated = index.truncated;
    setMatches((previous) =>
      previous?.query === query.search &&
      previous.current === current &&
      previous.total === total &&
      previous.truncated === truncated
        ? previous
        : { query: query.search, current, total, truncated },
    );
  }

  function find(query: string, move = findNext) {
    const view = getView();
    if (!view) return reset();
    const previous = getSearchQuery(view.state);
    // The header can navigate a query owned by CodeMirror's panel without
    // replacing its matching options or clearing it when the header closes.
    if (!query && previous !== headerQuery) return reset();
    if (previous.search !== query) {
      reset();
      headerQuery = new SearchQuery({ search: query });
      view.dispatch({ effects: setSearchQuery.of(headerQuery) });
    }
    if (!query) return reset();
    move(view);
    if (!index) report(view.state);
  }

  return {
    target: {
      kind: "editor" as const,
      matches,
      setQuery: (query: string) => find(query),
      clearQuery: () => find(""),
      findNext: (query: string) => find(query),
      findPrevious: (query: string) => find(query, findPrevious),
      focus: () => getView()?.focus(),
    },
    reset,
    // Only the header starts counting. CodeMirror's own find panel stays independent.
    extension: EditorView.updateListener.of(
      ({ state, docChanged, selectionSet }) => {
        if (!index) return;
        if (getSearchQuery(state) !== index.query) reset();
        else if (docChanged || selectionSet) report(state);
      },
    ),
  };
}
